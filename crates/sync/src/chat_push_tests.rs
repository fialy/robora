//! 8a's gate (docs/tasks/ios-chat.md, "the gate"): chat changes go only
//! to a hub that reads them, in batches of their own, after the notes; a
//! refused one never holds the notes back.

use super::*;
use crate::PushResult;
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Hub {
    reads: bool,
    refuse_chats: bool,
    batches: RefCell<Vec<Vec<Change>>>,
    hellos: Cell<usize>,
}

impl Transport for Hub {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        if changes.iter().any(|c| c.op.is_chat()) && (self.refuse_chats || !self.reads) {
            return Err(TransportError::Permanent("a chat change out of bounds".into()));
        }
        self.batches.borrow_mut().push(changes.to_vec());
        Ok(PushResult::default())
    }
    fn pull(&self, after: Option<u64>, _limit: usize) -> Result<crate::PullResult, TransportError> {
        Ok(crate::PullResult::from_rows([], after.unwrap_or(0), false))
    }
    fn reads_chats(&self) -> Result<bool, TransportError> {
        self.hellos.set(self.hellos.get() + 1);
        Ok(self.reads)
    }
}

fn device() -> Connection {
    let conn = learning_skills_store::open_in_memory().unwrap();
    log::enable_sync(&conn, Some("lib")).unwrap();
    conn
}

fn note(conn: &Connection, title: &str) {
    log::emit(conn, Op::NoteRenamed { uid: "n".into(), title: title.into() }).unwrap();
}

fn chat(conn: &Connection, uid: &str) {
    log::emit(conn, Op::ChatCreated { uid: uid.into(), created: 1 }).unwrap();
}

fn pending(conn: &Connection) -> Vec<(String, bool, bool)> {
    conn.prepare("SELECT kind, pushed, sent FROM pending_changes ORDER BY rowid").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

fn kinds(hub: &Hub) -> Vec<Vec<&'static str>> {
    hub.batches.borrow().iter().map(|b| b.iter().map(|c| c.op.kind()).collect()).collect()
}

#[test]
fn a_hub_that_doesnt_read_chats_gets_only_the_notes() {
    let conn = device();
    chat(&conn, "c1");
    note(&conn, "SYNC TEST a");
    chat(&conn, "c2");
    let hub = Hub::default();
    let r = sync_notes(&conn, &hub).unwrap();
    assert_eq!(kinds(&hub), [vec!["renamed"]]);
    assert_eq!(r.pushed, 1);
    // The chat changes stay pending, not sent, not pushed.
    assert_eq!(pending(&conn), [("chat_created".into(), false, false), ("renamed".into(), true, true), ("chat_created".into(), false, false)]);
    // Then a hub that reads them: they go, on their own.
    let hub = Hub { reads: true, ..Hub::default() };
    sync_notes(&conn, &hub).unwrap();
    assert_eq!(kinds(&hub), [vec!["chat_created", "chat_created"]]);
    assert!(pending(&conn).iter().all(|p| p.1));
}

#[test]
fn a_batch_never_mixes_chats_and_notes() {
    let conn = device();
    for i in 0..5 {
        note(&conn, &format!("SYNC TEST {i}"));
        chat(&conn, &format!("c{i}"));
    }
    let hub = Hub { reads: true, ..Hub::default() };
    sync_notes(&conn, &hub).unwrap();
    assert_eq!(kinds(&hub), [vec!["renamed"; 5], vec!["chat_created"; 5]], "notes first, then the chats");
    assert!(pending(&conn).iter().all(|p| p.1));
}

/// The hub refuses a chat batch (a 400): the notes went and keep going,
/// round after round; the chat change stays pending, not lost.
#[test]
fn a_refused_chat_change_doesnt_stop_the_notes() {
    let conn = device();
    chat(&conn, "c1");
    note(&conn, "SYNC TEST a");
    let hub = Hub { reads: true, refuse_chats: true, ..Hub::default() };
    let r = sync_notes(&conn, &hub).unwrap();
    assert_eq!(r.chats_refused, 1);
    note(&conn, "SYNC TEST b");
    let r = sync_notes(&conn, &hub).unwrap();
    assert_eq!(r.pushed, 1);
    assert_eq!(kinds(&hub), [vec!["renamed"], vec!["renamed"]]);
    assert_eq!(pending(&conn)[0], ("chat_created".into(), false, false), "kept, unsent");
}

#[test]
fn hello_is_asked_only_with_a_chat_change_pending() {
    let conn = device();
    note(&conn, "SYNC TEST a");
    let hub = Hub::default();
    sync_notes(&conn, &hub).unwrap();
    assert_eq!(hub.hellos.get(), 0);
    chat(&conn, "c1");
    sync_notes(&conn, &hub).unwrap();
    assert_eq!(hub.hellos.get(), 1);
}

/// A chat change out of bounds is refused before it's queued: it never
/// reaches the hub to be refused there.
#[test]
fn a_bad_chat_change_is_never_queued() {
    let conn = device();
    let bad = Op::ChatLineAdded { uid: "l".into(), chat_uid: "c".into(), kind: "tool".into(), text: "x".into(), ts: 1, provider: "claude".into(), part: 1, parts: 1 };
    assert!(log::emit(&conn, bad).is_err());
    assert!(log::emit(&conn, Op::ChatRenamed { uid: "c".into(), title: "x".repeat(201) }).is_err());
    assert!(pending(&conn).is_empty());
    chat(&conn, "c");
    assert_eq!(pending(&conn).len(), 1);
}
