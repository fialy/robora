//! 8a's chat delete with its line count (docs/tasks/ios-chat.md, "a delete
//! that hasn't seen every line is refused", the owner's yes): the hub
//! refuses a delete that saw fewer whole lines than it stores, and the
//! deleting device drops it, so both devices end the same.

mod common;

use common::*;
use learning_skills_hub::{Hub, SqliteStorage};
use learning_skills_store::change::{Change, Op};
use learning_skills_store::{chat, log};
use learning_skills_sync::{PullResult, PushResult, Transport, TransportError, sync_once};

/// The device's fake transport to a hub that says `"chats": 1`.
struct ReadsChats<'a>(&'a learning_skills_hub::testing::FakeTransport);

impl Transport for ReadsChats<'_> {
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
}

fn sync(d: &Device) {
    sync_once(&d.conn, &ReadsChats(&d.t)).unwrap();
}

fn settle_chats(ds: &[&Device]) {
    for _ in 0..6 {
        for d in ds {
            sync(d);
        }
    }
}

fn change(id: &str, ms: u64, op: Op) -> Change {
    let hlc = learning_skills_store::hlc::Hlc { wall_ms: ms, counter: 0, device: "d".into() }.to_string();
    Change::new(id.into(), "d".into(), "Mac".into(), hlc, LIBRARY.into(), op)
}

fn line(id: &str, uid: &str, part: u32, parts: u32) -> Change {
    change(id, 10, Op::ChatLineAdded { uid: uid.into(), chat_uid: "c".into(), kind: "user".into(), text: "SYNC TEST hi".into(), ts: 10, provider: "claude".into(), part, parts })
}

fn delete(id: &str, lines: u32) -> Change {
    change(id, 50, Op::ChatDeleted { uid: "c".into(), lines })
}

/// Both stores: a delete that saw every whole line goes, one that saw
/// fewer is stale and stored nowhere; a line in parts counts once whole;
/// lines earlier in the same push count.
#[test]
fn the_hub_refuses_a_delete_that_missed_a_line() {
    for sqlite in [false, true] {
        let mut hub = if sqlite { Hub::new(Box::new(SqliteStorage::in_memory().unwrap()), "local", LIBRARY) } else { Hub::in_memory(LIBRARY) };
        let created = change("c0", 1, Op::ChatCreated { uid: "c".into(), created: 1 });
        assert!(hub.push(&[created, line("l1", "a", 1, 1), line("l2a", "b", 1, 2)]).unwrap().stale.is_empty());
        assert_eq!(hub.push(&[delete("d0", 0)]).unwrap().stale, ["d0"], "sqlite {sqlite}: saw none of 1");
        assert!(hub.push(&[delete("d1", 1)]).unwrap().stale.is_empty(), "sqlite {sqlite}: the half line isn't one");
        let r = hub.push(&[line("l2b", "b", 2, 2), line("l3", "c3", 1, 1), delete("d2", 2)]).unwrap();
        assert_eq!(r.stale, ["d2"], "sqlite {sqlite}: 3 whole lines now, counted in the same push");
        assert!(hub.push(&[delete("d3", 3)]).unwrap().stale.is_empty());
        let stored: Vec<String> = hub.pull(None, 100).unwrap().changes.iter().map(|c| c.change.id.clone()).collect();
        assert!(!stored.contains(&"d0".to_string()) && !stored.contains(&"d2".to_string()), "sqlite {sqlite}: {stored:?}");
    }
}

/// Converted, sharing chat "c" with one line.
fn two(hub: &learning_skills_hub::SharedHub) -> (Device, Device) {
    let a = Device::new(hub, "A");
    let b = Device::new(hub, "B");
    for d in [&a, &b] {
        chat::migrate_chat_sync(&d.conn).unwrap();
    }
    chat::apply_chat_created(&a.conn, "c", 1).unwrap();
    log::emit(&a.conn, Op::ChatCreated { uid: "c".into(), created: 1 }).unwrap();
    add_line(&a, "l1");
    sync(&a);
    sync(&b);
    (a, b)
}

/// A line here, as this device makes one (recording it comes later in
/// phase 2; here it's emitted by hand).
fn add_line(d: &Device, uid: &str) {
    let c = log::emit(&d.conn, Op::ChatLineAdded { uid: uid.into(), chat_uid: "c".into(), kind: "user".into(), text: format!("SYNC TEST {uid}"), ts: 1, provider: "claude".into(), part: 1, parts: 1 }).unwrap();
    let l = chat::PulledLine { uid, chat_uid: "c", kind: "user", text: &format!("SYNC TEST {uid}"), hlc: &c.hlc, part: 1, parts: 1 };
    chat::apply_chat_line(&d.conn, &l).unwrap();
}

/// This device deletes the chat, as it will: marked, and the delete with
/// the lines it has.
fn delete_here(d: &Device) {
    let n: u32 = d.conn.query_row("SELECT count(*) FROM chat_lines l JOIN chats c ON c.id = l.chat_id WHERE c.uid = 'c'", [], |r| r.get(0)).unwrap();
    d.conn.execute("UPDATE chats SET deleted = 1 WHERE uid = 'c'", []).unwrap();
    log::emit(&d.conn, Op::ChatDeleted { uid: "c".into(), lines: n }).unwrap();
}

fn shown(d: &Device) -> (usize, i64) {
    let listed = chat::list_chats_in(&d.conn).unwrap().len();
    let lines = d.conn.query_row("SELECT count(*) FROM chat_lines", [], |r| r.get(0)).unwrap();
    (listed, lines)
}

/// A deletes while B adds a line, in both hub orders: both end with the
/// chat shown, with both lines, and nothing pending; A's stale delete is
/// dropped, not pushed again.
#[test]
fn a_delete_racing_a_new_line_ends_the_same_in_either_order() {
    for b_first in [true, false] {
        let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
        let (a, b) = two(&hub);
        add_line(&b, "l2");
        delete_here(&a);
        if b_first {
            sync(&b);
            sync(&a);
        } else {
            sync(&a);
            sync(&b);
        }
        settle_chats(&[&a, &b]);
        assert_eq!(shown(&a), (1, 2), "A, b_first {b_first}");
        assert_eq!(shown(&b), (1, 2), "B, b_first {b_first}");
        assert_eq!((a.pending(), b.pending()), (0, 0), "b_first {b_first}");
    }
}

/// A delete that saw every line goes, on both devices.
#[test]
fn a_delete_that_saw_every_line_goes_everywhere() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (a, b) = two(&hub);
    delete_here(&a);
    settle_chats(&[&a, &b]);
    assert_eq!(shown(&a).0, 0);
    assert_eq!(shown(&b).0, 0);
    assert_eq!(a.pending(), 0);
}

/// A has a line of its own not yet pushed, then deletes; B adds one. A's
/// line goes before its delete, and the hub counts B's too: stale.
#[test]
fn a_delete_after_its_own_unpushed_line_still_counts_the_other() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (a, b) = two(&hub);
    add_line(&a, "la");
    add_line(&b, "lb");
    sync(&b);
    delete_here(&a);
    settle_chats(&[&a, &b]);
    assert_eq!(shown(&a), (1, 3));
    assert_eq!(shown(&b), (1, 3));
}

/// A line's part stored twice (two devices sent it again after a start
/// over) with another part missing is still not whole: both stores count
/// a line's distinct parts, so a delete that saw no whole line goes.
#[test]
fn a_part_stored_twice_doesnt_make_a_line_whole() {
    for sqlite in [false, true] {
        let mut hub = if sqlite { Hub::new(Box::new(SqliteStorage::in_memory().unwrap()), "local", LIBRARY) } else { Hub::in_memory(LIBRARY) };
        let created = change("c0", 1, Op::ChatCreated { uid: "c".into(), created: 1 });
        assert!(hub.push(&[created, line("p1", "b", 1, 2), line("p1-again", "b", 1, 2)]).unwrap().stale.is_empty());
        assert!(hub.push(&[delete("d0", 0)]).unwrap().stale.is_empty(), "sqlite {sqlite}: part 2 never came, so no whole line");
    }
    for sqlite in [false, true] {
        let mut hub = if sqlite { Hub::new(Box::new(SqliteStorage::in_memory().unwrap()), "local", LIBRARY) } else { Hub::in_memory(LIBRARY) };
        let created = change("c0", 1, Op::ChatCreated { uid: "c".into(), created: 1 });
        hub.push(&[created, line("p1", "b", 1, 2), line("p1-again", "b", 1, 2), line("p2", "b", 2, 2), line("p2-again", "b", 2, 2)]).unwrap();
        assert_eq!(hub.push(&[delete("d0", 0)]).unwrap().stale, ["d0"], "sqlite {sqlite}: whole now, counted once");
        assert!(hub.push(&[delete("d1", 1)]).unwrap().stale.is_empty(), "sqlite {sqlite}: one line, not two");
    }
}
