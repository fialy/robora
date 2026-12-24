//! 8a, `chat_lines.sent` (the owner, 2026-12-22: "yes, chat lines may get
//! the sent column"): 0 not sent yet, 1 sent (or pulled: it came from the
//! hub), 2 held (in the chat before the conversion; phase 3 asks him).

use super::*;
use std::cell::Cell;

thread_local! {
    /// Fail between adding the column and holding the lines (tests only).
    pub static FAIL_MID_SENT: Cell<bool> = const { Cell::new(false) };
}

fn l(kind: &str, text: &str) -> ChatLine {
    ChatLine::new(kind, &format!("SYNC TEST {text}"))
}

/// Each line's `sent`, in order.
fn sent(conn: &Connection, id: i64) -> Vec<i64> {
    conn.prepare("SELECT sent FROM chat_lines WHERE chat_id = ? ORDER BY seq").unwrap().query_map([id], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

/// A chat saved before the conversion, as today's unconverted save does.
fn old_chat(conn: &mut Connection, n: usize) -> i64 {
    let lines: Vec<ChatLine> = (0..n).map(|i| l(if i % 2 == 0 { "user" } else { "assistant" }, &format!("old {i}"))).collect();
    save_chat_in(conn, None, "SYNC TEST old", &lines, 1).unwrap()
}

/// Lines in the chat at the conversion are held (2), not called sent; a
/// second open changes nothing.
#[test]
fn the_conversion_holds_the_lines_already_there() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 4);
    migrate_chat_sync(&conn).unwrap();
    assert_eq!(sent(&conn, id), [2, 2, 2, 2]);
    migrate_chat_sync(&conn).unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(sent(&conn, id), [2, 2, 2, 2]);
}

/// A line saved after the conversion starts not sent.
#[test]
fn a_new_line_starts_not_sent() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 2);
    migrate_chat_sync(&conn).unwrap();
    let (known, _): (Vec<_>, Vec<_>) = load_chat_lines_in(&conn, id).unwrap().into_iter().unzip();
    let mut with: Vec<(Option<String>, ChatLine)> = known.into_iter().zip((0..2).map(|i| l(if i % 2 == 0 { "user" } else { "assistant" }, &format!("old {i}")))).collect();
    with.push((None, l("user", "new")));
    let (id, _) = save_chat_lines_in(&mut conn, Some(id), "SYNC TEST old", &with, &[], 2).unwrap();
    assert_eq!(sent(&conn, id), [2, 2, 0]);
}

/// A line pulled from the hub is sent already: it's never logged again.
#[test]
fn a_pulled_line_is_sent() {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    assert!(apply_chat_created(&conn, "chat-1", 1).unwrap());
    let hlc = crate::hlc::Hlc::tick(None, 5, "other").to_string();
    let line = PulledLine { uid: "line-1", chat_uid: "chat-1", kind: "user", text: "SYNC TEST pulled", hlc: &hlc, part: 1, parts: 1 };
    assert_eq!(apply_chat_line(&conn, &line).unwrap(), ChatApplied::Applied);
    let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'chat-1'", [], |r| r.get(0)).unwrap();
    assert_eq!(sent(&conn, id), [1]);
}

/// An older build (481) saving the chat again keeps each line's `sent`:
/// a line it deletes and writes back is the same line, sent or not.
#[test]
fn an_older_save_keeps_each_lines_sent() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 3);
    migrate_chat_sync(&conn).unwrap();
    conn.execute("UPDATE chat_lines SET sent = 1 WHERE chat_id = ? AND seq = 1", [id]).unwrap();
    conn.execute("UPDATE chat_lines SET sent = 0 WHERE chat_id = ? AND seq = 2", [id]).unwrap();
    let lines: Vec<ChatLine> = load_chat_in(&conn, id).unwrap();
    // Build 481's save (18ccafa:147–154), as in chat_old_build_tests.
    let tx = conn.transaction().unwrap();
    tx.execute("DELETE FROM chat_lines WHERE chat_id = ?", [id]).unwrap();
    for (seq, line) in lines.iter().enumerate() {
        tx.execute("INSERT INTO chat_lines(chat_id, seq, kind, text) VALUES (?, ?, ?, ?)", params![id, seq as i64, line.kind, line.text]).unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(sent(&conn, id), [2, 1, 0]);
}

/// A library converted by an earlier build of 8a, without the column:
/// the next open adds it, its lines held, and the triggers carry it.
#[test]
fn a_library_converted_before_the_column_gets_it_held() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 2);
    migrate_chat_sync(&conn).unwrap();
    // As an earlier 8a build left it: no `sent`, and its own triggers.
    conn.execute_batch(
        "DROP TRIGGER chat_lines_keep_gone; DROP TRIGGER chat_lines_take_back; DROP TABLE chat_lines_gone;
         ALTER TABLE chat_lines DROP COLUMN sent;",
    )
    .unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(sent(&conn, id), [2, 2]);
    let gone_has: bool = conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines_gone') WHERE name = 'sent'", [], |_| Ok(true)).unwrap_or(false);
    assert!(gone_has, "the guard carries it");
}

/// A failure between adding the column and holding the lines leaves
/// neither: the next open finds every old line held, never at 0.
#[test]
fn a_failure_while_adding_the_column_leaves_the_lines_held_next_time() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 3);
    migrate_chat_sync(&conn).unwrap();
    conn.execute_batch(
        "DROP TRIGGER chat_lines_keep_gone; DROP TRIGGER chat_lines_take_back; DROP TABLE chat_lines_gone;
         ALTER TABLE chat_lines DROP COLUMN sent;",
    )
    .unwrap();
    FAIL_MID_SENT.with(|f| f.set(true));
    let r = chat_schema(&conn);
    FAIL_MID_SENT.with(|f| f.set(false));
    assert!(r.is_err());
    assert!(conn.query_row("SELECT 1 FROM pragma_table_info('chat_lines') WHERE name = 'sent'", [], |_| Ok(())).is_err(), "no column without its hold");
    chat_schema(&conn).unwrap();
    assert_eq!(sent(&conn, id), [2, 2, 2]);
}

// ---- sending what's done, once (step 2) ----

fn converted() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

/// The ops logged, in order: (type, the line's text or the title).
fn logged(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare("SELECT payload FROM pending_changes ORDER BY rowid")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|p| {
            let v: serde_json::Value = serde_json::from_str(&p.unwrap()).unwrap();
            let op = &v["op"];
            (op["type"].as_str().unwrap().to_string(), op["text"].as_str().or(op["title"].as_str()).unwrap_or("").to_string())
        })
        .collect()
}

fn ty(v: &[(String, String)]) -> Vec<&str> {
    v.iter().map(|(t, _)| t.as_str()).collect()
}

const NONE: Sending = Sending { open_from: None, providers: &[] };

/// Save `lines` (their uids as known) and send what's done.
fn save(conn: &mut Connection, id: Option<i64>, known: &[Option<String>], lines: &[ChatLine], open_from: Option<usize>) -> (i64, Vec<Option<String>>) {
    let with: Vec<_> = lines.iter().enumerate().map(|(i, l)| (known.get(i).cloned().flatten(), l.clone())).collect();
    let (id, uids) = save_and_send_chat_in(conn, id, "SYNC TEST chat", &with, &[], 1, &Sending { open_from, providers: &[] }).unwrap();
    (id, uids.into_iter().map(Some).collect())
}

/// A new chat's first lines carry its ChatCreated (and title) once; a
/// later line goes alone.
#[test]
fn a_new_chats_first_line_carries_its_chat_once() {
    let mut conn = converted();
    let mut lines = vec![l("user", "q"), l("assistant", "a")];
    let (id, uids) = save(&mut conn, None, &[], &lines, None);
    assert_eq!(ty(&logged(&conn)), ["ChatCreated", "ChatRenamed", "ChatLineAdded", "ChatLineAdded"]);
    assert_eq!(sent(&conn, id), [1, 1]);
    lines.push(l("user", "q2"));
    let (_, uids) = save(&mut conn, Some(id), &uids, &lines, None);
    assert_eq!(ty(&logged(&conn))[4..], ["ChatLineAdded"]);
    // Saved again, nothing new.
    let n = logged(&conn).len();
    save(&mut conn, Some(id), &uids, &lines, None);
    assert_eq!(logged(&conn).len(), n);
}

/// A reply saved five times while it streams goes once, at its last
/// text, when it's done.
#[test]
fn a_streaming_reply_goes_once_at_its_last_text() {
    let mut conn = converted();
    let mut lines = vec![l("user", "q"), l("assistant", "")];
    let (id, mut uids) = save(&mut conn, None, &[], &lines, Some(1));
    for i in 1..=5 {
        lines[1] = l("assistant", &"word ".repeat(i));
        uids = save(&mut conn, Some(id), &uids, &lines, Some(1)).1;
    }
    let texts: Vec<String> = logged(&conn).into_iter().filter(|(t, _)| t == "ChatLineAdded").map(|(_, x)| x).collect();
    assert_eq!(texts, ["SYNC TEST q"], "only the question while it streams");
    save(&mut conn, Some(id), &uids, &lines, None);
    let texts: Vec<String> = logged(&conn).into_iter().filter(|(t, _)| t == "ChatLineAdded").map(|(_, x)| x).collect();
    assert_eq!(texts, ["SYNC TEST q", &format!("SYNC TEST {}", "word ".repeat(5))]);
}

/// The app quit while a reply streamed: its line, as last saved, goes at
/// the next save after the chat is opened again.
#[test]
fn a_reply_cut_by_a_quit_goes_at_the_next_save() {
    let mut conn = converted();
    let lines = vec![l("user", "q"), l("assistant", "half a rep")];
    let (id, _) = save(&mut conn, None, &[], &lines, Some(1));
    assert_eq!(sent(&conn, id), [1, 0]);
    // Opened again: loaded with its uids, saved with nothing open.
    let (known, loaded): (Vec<_>, Vec<_>) = load_chat_lines_in(&conn, id).unwrap().into_iter().unzip();
    save(&mut conn, Some(id), &known, &loaded, None);
    assert_eq!(sent(&conn, id), [1, 1]);
    assert_eq!(logged(&conn).last().unwrap(), &("ChatLineAdded".to_string(), "SYNC TEST half a rep".to_string()));
}

/// A chat with held lines (from before the conversion) sends nothing,
/// new lines included, until phase 3.
#[test]
fn a_chat_with_held_lines_sends_nothing() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 2);
    migrate_chat_sync(&conn).unwrap();
    let (known, mut loaded): (Vec<_>, Vec<_>) = load_chat_lines_in(&conn, id).unwrap().into_iter().unzip();
    loaded.push(l("user", "new"));
    save(&mut conn, Some(id), &known, &loaded, None);
    assert!(logged(&conn).is_empty(), "{:?}", logged(&conn));
    assert_eq!(sent(&conn, id), [2, 2, 0]);
}

/// An empty chat from before the conversion, continued: its ChatCreated
/// goes with its first line.
#[test]
fn an_old_empty_chat_continued_takes_its_chat_along() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = save_chat_in(&mut conn, None, "SYNC TEST empty", &[], 1).unwrap();
    migrate_chat_sync(&conn).unwrap();
    save(&mut conn, Some(id), &[], &[l("user", "first")], None);
    assert_eq!(ty(&logged(&conn)), ["ChatCreated", "ChatRenamed", "ChatLineAdded"]);
}

/// A chat that came from the hub: a line added here goes alone, no
/// second ChatCreated; its pulled lines never go back.
#[test]
fn a_line_added_to_a_pulled_chat_goes_alone() {
    let mut conn = converted();
    apply_chat_created(&conn, "chat-1", 1).unwrap();
    let hlc = crate::hlc::Hlc::tick(None, 5, "other").to_string();
    apply_chat_line(&conn, &PulledLine { uid: "line-1", chat_uid: "chat-1", kind: "user", text: "SYNC TEST pulled", hlc: &hlc, part: 1, parts: 1 }).unwrap();
    let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'chat-1'", [], |r| r.get(0)).unwrap();
    let (known, mut loaded): (Vec<_>, Vec<_>) = load_chat_lines_in(&conn, id).unwrap().into_iter().unzip();
    loaded.push(l("assistant", "answer"));
    save(&mut conn, Some(id), &known, &loaded, None);
    assert_eq!(logged(&conn), [("ChatLineAdded".to_string(), "SYNC TEST answer".to_string())]);
}

/// Who answered goes with each line; one not in the list is "claude".
#[test]
fn each_line_says_who_answered() {
    let mut conn = converted();
    let lines = [l("user", "q"), l("assistant", "a"), l("assistant", "b")];
    let with: Vec<_> = lines.iter().map(|l| (None, l.clone())).collect();
    save_and_send_chat_in(&mut conn, None, "", &with, &[], 1, &Sending { open_from: None, providers: &["local", "local", "gpt"] }).unwrap();
    let providers: Vec<String> = conn
        .prepare("SELECT json_extract(payload, '$.op.provider') FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded' ORDER BY rowid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(providers, ["local", "local", "claude"]);
    assert_eq!(ty(&logged(&conn))[..1], ["ChatCreated"], "no title: no rename");
}

/// A line over 256 KB goes in parts under one uid, cut between letters.
#[test]
fn a_long_line_goes_in_parts() {
    let mut conn = converted();
    let long = "é".repeat(300 * 1024);
    let with = vec![(None, ChatLine::new("assistant", &long))];
    save_and_send_chat_in(&mut conn, None, "", &with, &[], 1, &NONE).unwrap();
    let parts: Vec<(String, i64, i64)> = conn
        .prepare("SELECT json_extract(payload, '$.op.text'), json_extract(payload, '$.op.part'), json_extract(payload, '$.op.parts') FROM pending_changes WHERE json_extract(payload, '$.op.type') = 'ChatLineAdded' ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|(t, _, n)| t.len() <= crate::change::CHAT_PART_MAX && *n == 3));
    assert_eq!(parts.iter().map(|(t, _, _)| t.as_str()).collect::<String>(), long);
}

/// No save drops a line sent or held: by uid (`dropped`) or past the end
/// (a save by place); one never sent still goes. Replacing a sent line
/// fails and changes nothing.
#[test]
fn no_save_drops_a_sent_or_held_line() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let held = old_chat(&mut conn, 1);
    migrate_chat_sync(&conn).unwrap();
    let lines = vec![l("user", "q"), l("assistant", "a")];
    let (id, uids) = save(&mut conn, None, &[], &lines, Some(1));
    assert_eq!(sent(&conn, id), [1, 0]);
    save_chat_lines_in(&mut conn, Some(id), "SYNC TEST chat", &[], &[uids[0].clone().unwrap(), uids[1].clone().unwrap()], 2).unwrap();
    assert_eq!(sent(&conn, id), [1], "the sent one stays, the unsent one goes");
    save_chat_in(&mut conn, Some(id), "SYNC TEST chat", &[], 3).unwrap();
    assert_eq!(sent(&conn, id), [1], "past the end: a sent line stays");
    save_chat_in(&mut conn, Some(held), "SYNC TEST old", &[], 3).unwrap();
    assert_eq!(sent(&conn, held), [2], "a held line stays");
    let before = sent(&conn, id);
    assert!(save_chat_in(&mut conn, Some(id), "SYNC TEST chat", &[l("error", "other")], 4).is_err(), "a sent line isn't replaced");
    assert_eq!(sent(&conn, id), before);
}

/// Converted, a delete hides the chat and keeps its lines; one on the hub
/// sends ChatDeleted with the lines it has, one never sent sends nothing.
#[test]
fn a_delete_here_hides_the_chat_and_counts_its_lines() {
    let mut conn = converted();
    let lines = vec![l("user", "q"), l("assistant", "a"), l("user", "q2")];
    let (id, _) = save(&mut conn, None, &[], &lines, Some(2));
    let n = logged(&conn).len();
    delete_chat_in(&mut conn, id).unwrap();
    let after = conn.prepare("SELECT json_extract(payload, '$.op.lines') FROM pending_changes ORDER BY rowid").unwrap().query_map([], |r| r.get::<_, Option<i64>>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(after.len(), n + 1);
    assert_eq!(after.last().unwrap(), &Some(2), "only the lines the hub can have: the open one isn't");
    assert!(list_chats_in(&conn).unwrap().iter().all(|c| c.id != id), "not listed");
    assert_eq!(sent(&conn, id).len(), 3, "its lines kept");
    let quiet = save_chat_in(&mut conn, None, "SYNC TEST never sent", &[l("user", "x")], 5).unwrap();
    let n = logged(&conn).len();
    delete_chat_in(&mut conn, quiet).unwrap();
    assert_eq!(logged(&conn).len(), n, "never on the hub: nothing to send");
}

/// A rename before the chat's first line goes rides with it; after, it
/// goes on its own, its clock time the title's.
#[test]
fn a_rename_goes_once_the_chat_is_on_the_hub() {
    let mut conn = converted();
    let lines = vec![l("user", "q"), l("assistant", "")];
    let (id, uids) = save(&mut conn, None, &[], &lines, Some(0));
    rename_chat_in(&conn, id, "SYNC TEST renamed").unwrap();
    assert!(logged(&conn).is_empty());
    let with: Vec<_> = lines.iter().enumerate().map(|(i, l)| (uids[i].clone(), l.clone())).collect();
    save_and_send_chat_in(&mut conn, Some(id), "SYNC TEST renamed", &with, &[], 2, &Sending { open_from: Some(1), providers: &[] }).unwrap();
    assert_eq!(logged(&conn)[..2], [("ChatCreated".to_string(), String::new()), ("ChatRenamed".to_string(), "SYNC TEST renamed".to_string())]);
    rename_chat_in(&conn, id, "SYNC TEST again").unwrap();
    let last = logged(&conn).last().cloned().unwrap();
    assert_eq!(last, ("ChatRenamed".to_string(), "SYNC TEST again".to_string()));
    let (title_hlc, change_hlc): (String, String) = conn
        .query_row("SELECT (SELECT title_hlc FROM chats WHERE id = ?), (SELECT hlc FROM pending_changes ORDER BY rowid DESC LIMIT 1)", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(title_hlc, change_hlc);
}

/// A chat with held lines counts only its sent ones (pulled from the hub,
/// or sent): a held or unsent line here never stands in for one from
/// elsewhere. With none sent, it isn't on the hub: hidden here, nothing sent.
#[test]
fn a_delete_counts_only_sent_lines_held_ones_too() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    let id = old_chat(&mut conn, 3);
    migrate_chat_sync(&conn).unwrap();
    delete_chat_in(&mut conn, id).unwrap();
    assert!(logged(&conn).is_empty(), "held only: not on the hub");
    // As an earlier 8a build may leave it: some lines also on the hub.
    conn.execute("UPDATE chats SET deleted = 0 WHERE id = ?", [id]).unwrap();
    conn.execute("UPDATE chat_lines SET sent = 1 WHERE chat_id = ? AND seq = 0", [id]).unwrap();
    delete_chat_in(&mut conn, id).unwrap();
    let lines: i64 = conn.query_row("SELECT json_extract(payload, '$.op.lines') FROM pending_changes ORDER BY rowid DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(lines, 1, "the one sent line; the two held don't count");
}

/// A chat whose only unsent line is of a kind no other device reads sends
/// nothing, and its ChatCreated isn't logged again at every save.
#[test]
fn a_line_of_an_unknown_kind_sends_nothing_ever() {
    let mut conn = converted();
    let with = vec![(None, ChatLine::new("tool", "SYNC TEST step"))];
    let (id, uids) = save_and_send_chat_in(&mut conn, None, "SYNC TEST t", &with, &[], 1, &NONE).unwrap();
    let with = vec![(Some(uids[0].clone()), ChatLine::new("tool", "SYNC TEST step"))];
    save_and_send_chat_in(&mut conn, Some(id), "SYNC TEST t", &with, &[], 2, &NONE).unwrap();
    assert!(logged(&conn).is_empty(), "{:?}", logged(&conn));
}
