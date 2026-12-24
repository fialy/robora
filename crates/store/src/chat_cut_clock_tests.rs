//! The cut as a clock (chat-cut-fixes.md, B): a synced chat's lines load
//! in clock order, so a cut kept as a count moves when a late line with
//! an older clock arrives. Kept as the last cut line's clock, it can't.

use super::*;

fn migrated() -> Connection {
    let conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    migrate_chat_sync(&conn).unwrap();
    conn
}

fn at(ms: u64) -> String {
    crate::hlc::Hlc { wall_ms: ms, counter: 0, device: "b".into() }.to_string()
}

fn add(conn: &Connection, uid: &str, text: &str, ms: u64) {
    let hlc = at(ms);
    let l = PulledLine { uid, chat_uid: "c1", kind: "user", text, hlc: &hlc, part: 1, parts: 1 };
    assert_eq!(apply_chat_line(conn, &l).unwrap(), ChatApplied::Applied);
}

/// A synced chat with three lines, at 10, 20 and 30.
fn chat(conn: &Connection) -> i64 {
    apply_chat_created(conn, "c1", 1_766_260_000_000).unwrap();
    add(conn, "l1", "before one", 10);
    add(conn, "l2", "before two", 20);
    add(conn, "l3", "before three", 30);
    conn.query_row("SELECT id FROM chats WHERE uid = 'c1'", [], |r| r.get(0)).unwrap()
}

/// What the next turn may send: the lines after the cut, as the app
/// slices them.
fn sent_on(conn: &Connection, id: i64) -> Vec<String> {
    let lines = load_chat_lines_in(conn, id).unwrap();
    let cut = chat_cut_in(conn, id).min(lines.len());
    lines[cut..].iter().map(|(_, l)| l.text.clone()).collect()
}

#[test]
fn a_late_older_line_never_moves_a_pre_lock_line_past_the_cut() {
    let conn = migrated();
    let id = chat(&conn);
    cut_chats_in(&conn).unwrap();
    assert!(sent_on(&conn, id).is_empty());
    // A line from before the lock, pulled late: it sorts first.
    add(&conn, "l0", "late, older", 5);
    let sent = sent_on(&conn, id);
    assert!(!sent.iter().any(|t| t.starts_with("before")), "a line from before the lock would go to the AI: {sent:?}");
    add(&conn, "l4", "after the lock", 40);
    assert_eq!(sent_on(&conn, id), ["after the lock"]);
    assert_eq!(lines_after_cut_in(&conn, id).unwrap().into_iter().map(|(_, l)| l.text).collect::<Vec<_>>(), ["after the lock"]);
}

#[test]
fn an_old_count_converts_to_the_same_cut_once() {
    let conn = migrated();
    let id = chat(&conn);
    conn.execute("INSERT INTO meta(key, value) VALUES ('ai.chat_cut', ?)", [format!("{{\"{id}\":2}}")]).unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(chat_cut_in(&conn, id), 2, "the same cut");
    let once: String = conn.query_row("SELECT value FROM meta WHERE key = 'ai.chat_cut'", [], |r| r.get(0)).unwrap();
    assert!(once.contains(&at(20)), "kept as the clock of its second line: {once}");
    chat_schema(&conn).unwrap();
    let twice: String = conn.query_row("SELECT value FROM meta WHERE key = 'ai.chat_cut'", [], |r| r.get(0)).unwrap();
    assert_eq!(once, twice, "a second run changes nothing");
    add(&conn, "l0", "late, older", 5);
    assert_eq!(sent_on(&conn, id), ["before three"], "converted, a late line doesn't move it");
}

#[test]
fn an_unreadable_cut_still_means_all_cut() {
    let conn = migrated();
    let id = chat(&conn);
    conn.execute("INSERT INTO meta(key, value) VALUES ('ai.chat_cut', 'x')", []).unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(chat_cut_in(&conn, id), usize::MAX);
    assert_eq!(cut_of_in(&conn, id), ChatCut::All);
    assert!(lines_after_cut_in(&conn, id).unwrap().is_empty());
}

#[test]
fn a_clock_cut_never_moves_back_and_can_be_cut_at_the_last_line() {
    let conn = migrated();
    let id = chat(&conn);
    cut_chats_in(&conn).unwrap();
    set_chat_cut_in(&conn, id, 1).unwrap();
    assert_eq!(chat_cut_in(&conn, id), 3, "the app's older count doesn't undo it");
    add(&conn, "l4", "a stopped turn's line", 40);
    assert_eq!(chat_cut_in(&conn, id), 3);
    cut_chat_now_in(&conn, id).unwrap();
    assert_eq!(chat_cut_in(&conn, id), 4);
    assert_eq!(cut_of_in(&conn, id), ChatCut::Through { hlc: at(40), uid: "l4".into() });
    add(&conn, "l5", "next", 50);
    set_chat_cut_in(&conn, id, 5).unwrap();
    assert_eq!(chat_cut_in(&conn, id), 5, "a later one still moves it on");
}

#[test]
fn a_library_migrated_for_sync_converts_its_cuts_in_the_migration() {
    let mut conn = crate::open_in_memory().unwrap();
    chat_schema(&conn).unwrap();
    assert!(!chats_synced(&conn));
    let l = |t: &str| ChatLine::new("user", t);
    let id = save_chat_in(&mut conn, None, "t", &[l("one"), l("two"), l("three")], 1).unwrap();
    set_chat_cut_in(&conn, id, 2).unwrap();
    assert_eq!(cut_of_in(&conn, id), ChatCut::Lines(2));
    migrate_chat_sync(&conn).unwrap();
    assert!(matches!(cut_of_in(&conn, id), ChatCut::Through { .. }), "{:?}", cut_of_in(&conn, id));
    assert_eq!(chat_cut_in(&conn, id), 2);
    assert_eq!(lines_after_cut_in(&conn, id).unwrap().into_iter().map(|(_, l)| l.text).collect::<Vec<_>>(), ["three"]);
}

/// A line with no clock loads first (NULL sorts first): it's cut, or the
/// slice after the cut would start early and send a pre-cut line.
#[test]
fn a_line_with_no_clock_is_cut_as_it_loads_first() {
    let conn = migrated();
    let id = chat(&conn);
    cut_chats_in(&conn).unwrap();
    conn.execute("INSERT INTO chat_lines(chat_id, seq, kind, text, uid, hlc, sent) VALUES (?, 3, 'user', 'no clock', 'lx', NULL, 1)", [id]).unwrap();
    assert_eq!(load_chat_lines_in(&conn, id).unwrap()[0].1.text, "no clock");
    assert_eq!(chat_cut_in(&conn, id), 4);
    assert!(sent_on(&conn, id).is_empty(), "{:?}", sent_on(&conn, id));
}

/// Never uncut (the researcher's ruling): where `seq` and clock order
/// differ, an old count becomes the newest clock among its first lines
/// by `seq`, which covers them in either order.
#[test]
fn an_old_count_converts_so_no_line_it_cut_in_either_order_is_uncut() {
    let conn = migrated();
    apply_chat_created(&conn, "c1", 1_766_260_000_000).unwrap();
    // Stored in this order: seq "later, 60", "earlier, 5", "last, 70";
    // they load "earlier, 5", "later, 60", "last, 70".
    add(&conn, "la", "later", 60);
    add(&conn, "lb", "earlier", 5);
    add(&conn, "lc", "last", 70);
    let id: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'c1'", [], |r| r.get(0)).unwrap();
    conn.execute("INSERT INTO meta(key, value) VALUES ('ai.chat_cut', ?)", [format!("{{\"{id}\":2}}")]).unwrap();
    chat_schema(&conn).unwrap();
    assert_eq!(sent_on(&conn, id), ["last"], "both of the first two, in either order, stay cut");
}

/// The app may cut more lines than are saved yet (a turn under way at
/// the lock): the cut stays a count until they exist, so the lines saved
/// later, with later clocks, are cut too, and a reopen makes it a clock.
#[test]
fn a_cut_past_the_saved_lines_covers_them_once_saved() {
    let conn = migrated();
    let id = chat(&conn);
    set_chat_cut_in(&conn, id, 5).unwrap();
    assert_eq!(cut_of_in(&conn, id), ChatCut::Lines(5), "not a clock that's too early");
    add(&conn, "l4", "saved after the cut", 40);
    add(&conn, "l5", "saved after the cut too", 50);
    chat_schema(&conn).unwrap();
    assert!(matches!(cut_of_in(&conn, id), ChatCut::Through { .. }));
    assert!(sent_on(&conn, id).is_empty(), "{:?}", sent_on(&conn, id));
    add(&conn, "l6", "after", 60);
    assert_eq!(sent_on(&conn, id), ["after"]);
}

/// The boundary: a pulled line whose clock isn't in the form this build
/// writes is never placed (it waits, kept).
#[test]
fn a_pulled_line_with_a_malformed_clock_waits() {
    let conn = migrated();
    let id = chat(&conn);
    for bad in ["5.0.b", "x", "", "0000000000000005.000000"] {
        let l = PulledLine { uid: "lz", chat_uid: "c1", kind: "user", text: "odd clock", hlc: bad, part: 1, parts: 1 };
        assert_eq!(apply_chat_line(&conn, &l).unwrap(), ChatApplied::Waits, "{bad:?}");
    }
    assert_eq!(load_chat_lines_in(&conn, id).unwrap().len(), 3);
}

/// A store-wide cut (a lock) never lowers a chat's cut either: one the
/// app set past its saved lines keeps covering them, and a chat with no
/// saved lines keeps its cut.
#[test]
fn a_lock_never_lowers_a_cut_set_past_the_saved_lines() {
    let conn = migrated();
    let id = chat(&conn);
    set_chat_cut_in(&conn, id, 5).unwrap();
    apply_chat_created(&conn, "c2", 1_766_260_000_000).unwrap();
    let empty: i64 = conn.query_row("SELECT id FROM chats WHERE uid = 'c2'", [], |r| r.get(0)).unwrap();
    set_chat_cut_in(&conn, empty, 2).unwrap();
    cut_chats_in(&conn).unwrap();
    assert_eq!(cut_of_in(&conn, id), ChatCut::Lines(5), "not lowered to its 3 saved lines");
    assert_eq!(cut_of_in(&conn, empty), ChatCut::Lines(2), "kept for a chat with no lines yet");
    add(&conn, "l4", "saved after", 40);
    add(&conn, "l5", "saved after too", 50);
    assert!(sent_on(&conn, id).is_empty(), "{:?}", sent_on(&conn, id));
}

/// restate-chat-lines.md test 12: a line saved, the chat cut, then the
/// line sent. Its row takes its change's clock (the one every other
/// device stores), and the cut rises with it: still cut, never uncut. A
/// line saved after the cut stays after it.
#[test]
fn sending_a_line_saved_before_the_cut_keeps_it_cut() {
    let mut conn = migrated();
    crate::log::enable_sync(&conn, None).unwrap();
    let first = [ChatLine::new("user", "SYNC TEST before the lock"), ChatLine::new("assistant", "SYNC TEST its answer")];
    let saved: Vec<_> = first.iter().map(|l| (None, l.clone())).collect();
    let (id, uids) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &saved, &[], 1).unwrap();
    cut_chats_in(&conn).unwrap();
    let mut lines: Vec<_> = uids.iter().cloned().map(Some).zip(first.iter().cloned()).collect();
    lines.push((None, ChatLine::new("user", "SYNC TEST after the lock")));
    save_and_send_chat_in(&mut conn, Some(id), "SYNC TEST", &lines, &[], 2, &Sending { open_from: None, providers: &[] }).unwrap();
    assert_eq!(sent_on(&conn, id), ["SYNC TEST after the lock"], "still cut");
    let ops: std::collections::HashMap<String, String> = conn
        .prepare("SELECT payload FROM pending_changes WHERE kind = 'chat_line'")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|p| Change::from_json(&p.unwrap()).unwrap())
        .map(|c| match c.op {
            Op::ChatLineAdded { uid, .. } => (uid, c.hlc),
            _ => unreachable!(),
        })
        .collect();
    let rows: Vec<(String, String)> =
        conn.prepare("SELECT uid, hlc FROM chat_lines WHERE chat_id = ? ORDER BY hlc, uid").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(rows.len(), 3);
    for (uid, hlc) in &rows {
        assert_eq!(ops.get(uid), Some(hlc), "the row's clock is its change's");
    }
    let ChatCut::Through { hlc, uid } = cut_of_in(&conn, id) else { panic!("a clock cut") };
    assert!((&hlc, &uid) >= (&rows[1].1, &rows[1].0), "the cut is at or after the cut lines' new clocks");
}

/// The Mac takes a phone's relayed line (2b) under the phone's clock;
/// sending it from here keeps that clock (decided by the clock's device
/// part), so the Mac and the phone agree. The Mac's own line, sent with
/// it, takes its change's clock.
#[test]
fn a_relayed_line_keeps_the_phones_clock_when_the_mac_sends_it() {
    let mut conn = migrated();
    crate::log::enable_sync(&conn, None).unwrap();
    let phone = crate::hlc::Hlc { wall_ms: crate::now_ms(), counter: 0, device: "phone-1".into() }.to_string();
    let id = take_relay_line_in(&mut conn, "c9", "relayed", "SYNC TEST from the phone", &phone, crate::now_ms()).unwrap().unwrap();
    let mut lines = load_chat_lines_in(&conn, id).unwrap();
    lines.push((None, ChatLine::new("assistant", "SYNC TEST the Mac's answer")));
    save_and_send_chat_in(&mut conn, Some(id), "SYNC TEST", &lines, &[], 2, &Sending { open_from: None, providers: &[] }).unwrap();
    let clocks = row_and_op_clocks(&conn, id);
    let relayed = &clocks["relayed"];
    assert_eq!(relayed.0, phone, "the phone's clock kept");
    let (row, op) = clocks.iter().find(|(u, _)| *u != "relayed").map(|(_, c)| c.clone()).unwrap();
    assert_eq!(Some(row), op, "the Mac's own line takes its change's clock");
}

/// `save_and_send_keeping_clock_in` keeps only the lines it names (the
/// phone's relayed one): the phone's other line still takes its change's
/// clock.
#[test]
fn only_the_named_line_keeps_its_clock() {
    let mut conn = migrated();
    crate::log::enable_sync(&conn, None).unwrap();
    let new = [ChatLine::new("user", "SYNC TEST relayed"), ChatLine::new("user", "SYNC TEST typed here")];
    let saved: Vec<_> = new.iter().map(|l| (None, l.clone())).collect();
    let (id, uids) = save_chat_lines_in(&mut conn, None, "SYNC TEST", &saved, &[], 1).unwrap();
    let before = row_and_op_clocks(&conn, id);
    let lines: Vec<_> = uids.iter().cloned().map(Some).zip(new.iter().cloned()).collect();
    save_and_send_keeping_clock_in(&mut conn, Some(id), "SYNC TEST", &lines, &[], 2, &Sending { open_from: None, providers: &[] }, &uids[..1]).unwrap();
    let after = row_and_op_clocks(&conn, id);
    assert_eq!(after[&uids[0]].0, before[&uids[0]].0, "the relayed line keeps its clock");
    assert_eq!(Some(after[&uids[1]].0.clone()), after[&uids[1]].1, "the other takes its change's clock");
    assert_ne!(after[&uids[1]].0, before[&uids[1]].0);
}

/// Each line's (row clock, its queued change's clock), by uid.
fn row_and_op_clocks(conn: &Connection, id: i64) -> std::collections::HashMap<String, (String, Option<String>)> {
    let ops: std::collections::HashMap<String, String> = conn
        .prepare("SELECT payload FROM pending_changes WHERE kind = 'chat_line'")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .filter_map(|p| match Change::from_json(&p.unwrap()) {
            Some(Change { op: Op::ChatLineAdded { uid, .. }, hlc, .. }) => Some((uid, hlc)),
            _ => None,
        })
        .collect();
    conn.prepare("SELECT uid, hlc FROM chat_lines WHERE chat_id = ?")
        .unwrap()
        .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .map(|(u, h)| {
            let op = ops.get(&u).cloned();
            (u, (h, op))
        })
        .collect()
}
