//! 8a: chats as this device saves them, through a hub to another device
//! (`chat::save_and_send_chat_in`, `chat_lines.sent`): each finished line
//! goes once, its chat with the first, and a local delete is counted.

mod common;

use common::*;
use learning_skills_store::chat::{self, ChatLine, Sending};
use learning_skills_store::change::Change;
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

fn settle(ds: &[&Device]) {
    for _ in 0..6 {
        for d in ds {
            sync_once(&d.conn, &ReadsChats(&d.t)).unwrap();
        }
    }
}

fn converted(hub: &learning_skills_hub::SharedHub, name: &str) -> Device {
    let d = Device::new(hub, name);
    chat::migrate_chat_sync(&d.conn).unwrap();
    d
}

fn l(kind: &str, text: &str) -> ChatLine {
    ChatLine::new(kind, &format!("SYNC TEST {text}"))
}

const DONE: Sending = Sending { open_from: None, providers: &[] };

/// Chat `id` here as loaded, with `more` lines after it, saved and sent.
fn add(d: &mut Device, id: i64, more: &[ChatLine], sending: &Sending) -> Vec<String> {
    let mut with: Vec<(Option<String>, ChatLine)> = chat::load_chat_lines_in(&d.conn, id).unwrap().into_iter().collect();
    with.extend(more.iter().map(|l| (None, l.clone())));
    let title = chat::list_chats_in(&d.conn).unwrap().into_iter().find(|c| c.id == id).map(|c| c.title).unwrap_or_default();
    chat::save_and_send_chat_in(&mut d.conn, Some(id), &title, &with, &[], 2, sending).unwrap().1
}

/// The chats listed here: (title, lines in order).
fn chats(d: &Device) -> Vec<(String, Vec<String>)> {
    chat::list_chats_in(&d.conn)
        .unwrap()
        .into_iter()
        .map(|c| (c.title, chat::load_chat_lines_in(&d.conn, c.id).unwrap().into_iter().map(|(_, l)| l.text).collect()))
        .collect()
}

/// A new chat goes with its title and lines; once the hub has taken them
/// (and A's pending rows are gone), saving it again sends nothing.
#[test]
fn a_chat_goes_once_and_a_later_save_sends_nothing() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, b) = (converted(&hub, "A"), converted(&hub, "B"));
    let lines = [l("user", "q"), l("assistant", "a")];
    let with: Vec<_> = lines.iter().map(|l| (None, l.clone())).collect();
    let (id, _) = chat::save_and_send_chat_in(&mut a.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[&a, &b]);
    assert_eq!(chats(&b), [("SYNC TEST chat".to_string(), vec!["SYNC TEST q".to_string(), "SYNC TEST a".to_string()])]);
    assert_eq!(a.pending(), 0, "taken by the hub");
    add(&mut a, id, &[], &DONE);
    assert_eq!(a.pending(), 0, "saved again: nothing new");
    settle(&[&a, &b]);
    assert_eq!(chats(&b)[0].1.len(), 2);
}

/// An empty chat from before the conversion, continued after it, arrives
/// with its chat and its line.
#[test]
fn an_old_empty_chat_continued_arrives_whole() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let mut a = Device::new(&hub, "A");
    chat::chat_schema(&a.conn).unwrap();
    let id = chat::save_chat_in(&mut a.conn, None, "SYNC TEST old empty", &[], 1).unwrap();
    chat::migrate_chat_sync(&a.conn).unwrap();
    let b = converted(&hub, "B");
    add(&mut a, id, &[l("user", "first")], &DONE);
    settle(&[&a, &b]);
    assert_eq!(chats(&b), [("SYNC TEST old empty".to_string(), vec!["SYNC TEST first".to_string()])]);
}

/// A deletes while B adds a line: the hub refuses A's delete, and A gets
/// the chat back with every line; both end the same.
#[test]
fn a_refused_delete_brings_the_chat_back_with_every_line() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, mut b) = (converted(&hub, "A"), converted(&hub, "B"));
    let with = vec![(None, l("user", "q"))];
    let (id_a, _) = chat::save_and_send_chat_in(&mut a.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[&a, &b]);
    let id_b = chat::list_chats_in(&b.conn).unwrap()[0].id;
    add(&mut b, id_b, &[l("user", "from B")], &DONE);
    settle(&[&b]);
    chat::delete_chat_in(&mut a.conn, id_a).unwrap();
    assert!(chats(&a).is_empty(), "hidden here at once");
    settle(&[&a, &b]);
    let both = vec!["SYNC TEST q".to_string(), "SYNC TEST from B".to_string()];
    assert_eq!(chats(&a), [("SYNC TEST chat".to_string(), both.clone())], "back, with B's line");
    assert_eq!(chats(&b), [("SYNC TEST chat".to_string(), both)]);
    assert_eq!((a.pending(), b.pending()), (0, 0));
}

/// A reply that never got sent (Stop dropped it) is gone here; the chat
/// can still be deleted everywhere: the count matches the hub's.
#[test]
fn a_chat_that_lost_an_unsent_line_can_still_be_deleted() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, b) = (converted(&hub, "A"), converted(&hub, "B"));
    let with = vec![(None, l("user", "q")), (None, l("assistant", "never finished"))];
    let (id, uids) = chat::save_and_send_chat_in(&mut a.conn, None, "SYNC TEST chat", &with, &[], 1, &Sending { open_from: Some(1), providers: &[] }).unwrap();
    // Stopped: the open reply is dropped.
    let kept = vec![(Some(uids[0].clone()), l("user", "q"))];
    chat::save_and_send_chat_in(&mut a.conn, Some(id), "SYNC TEST chat", &kept, &[uids[1].clone()], 2, &DONE).unwrap();
    settle(&[&a, &b]);
    assert_eq!(chats(&b)[0].1.len(), 1);
    chat::delete_chat_in(&mut a.conn, id).unwrap();
    settle(&[&a, &b]);
    assert!(chats(&a).is_empty() && chats(&b).is_empty(), "deleted on both");
    assert_eq!(a.pending(), 0, "not refused");
}

/// A transport whose pulls bring nothing: what a push alone leaves.
struct PushOnly<'a>(&'a learning_skills_hub::testing::FakeTransport);

impl Transport for PushOnly<'_> {
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, _limit: usize) -> Result<PullResult, TransportError> {
        Ok(PullResult { changes: Vec::new(), next_cursor: after.unwrap_or(0), has_more: false, stopped: None, unreadable: None, start_over: None, fps: Default::default() })
    }
}

/// The hub refuses our delete as stale: the chat shows here again at
/// once, before the missed line is pulled.
#[test]
fn a_refused_delete_shows_the_chat_again_at_once() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, mut b) = (converted(&hub, "A"), converted(&hub, "B"));
    let with = vec![(None, l("user", "q"))];
    let (id_a, _) = chat::save_and_send_chat_in(&mut a.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[&a, &b]);
    let id_b = chat::list_chats_in(&b.conn).unwrap()[0].id;
    add(&mut b, id_b, &[l("user", "from B")], &DONE);
    settle(&[&b]);
    chat::delete_chat_in(&mut a.conn, id_a).unwrap();
    sync_once(&a.conn, &PushOnly(&a.t)).unwrap();
    assert_eq!(chats(&a), [("SYNC TEST chat".to_string(), vec!["SYNC TEST q".to_string()])], "shown again, before B's line comes");
    assert_eq!(a.pending(), 0, "the refused delete is gone");
}

/// The reviewer's probe: A's own open (unsent) line never stands in for
/// B's line that A's delete didn't see. The hub refuses the delete, and
/// both devices end with the chat and every line.
#[test]
fn an_unsent_line_here_never_covers_a_line_from_elsewhere() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, mut b) = (converted(&hub, "A"), converted(&hub, "B"));
    let with: Vec<_> = [l("user", "q"), l("assistant", "a")].iter().map(|l| (None, l.clone())).collect();
    let (id, _) = chat::save_and_send_chat_in(&mut a.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[&a, &b]);
    add(&mut a, id, &[l("user", "a's open")], &Sending { open_from: Some(2), providers: &[] });
    let bid = chat::list_chats_in(&b.conn).unwrap()[0].id;
    add(&mut b, bid, &[l("user", "b's line")], &DONE);
    sync_once(&b.conn, &ReadsChats(&b.t)).unwrap();
    chat::delete_chat_in(&mut a.conn, id).unwrap();
    settle(&[&a, &b]);
    assert!(!chats(&b).is_empty(), "B's line lost to a delete that never saw it");
    assert!(chats(&b)[0].1.contains(&"SYNC TEST b's line".to_string()));
    assert!(chats(&a)[0].1.contains(&"SYNC TEST b's line".to_string()));
}

/// A device with chats from before the conversion, converted.
fn with_old_chats(hub: &learning_skills_hub::SharedHub) -> (Device, i64) {
    let mut a = Device::new(hub, "A");
    chat::chat_schema(&a.conn).unwrap();
    let id = chat::save_chat_in(&mut a.conn, None, "SYNC TEST old", &[l("user", "old q"), l("assistant", "old a")], 1).unwrap();
    let gone = chat::save_chat_in(&mut a.conn, None, "SYNC TEST deleted", &[l("user", "gone")], 2).unwrap();
    chat::migrate_chat_sync(&a.conn).unwrap();
    chat::delete_chat_in(&mut a.conn, gone).unwrap();
    (a, id)
}

/// The owner's answer, through the hub: "send" brings each old chat that
/// is still shown to the other device, whole; "only new ones" brings
/// none, and an old chat continued brings only its new line.
#[test]
fn old_chats_arrive_as_he_answered() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (a, _) = with_old_chats(&hub);
    let b = converted(&hub, "B");
    assert_eq!(chat::held_chats_in(&a.conn).unwrap(), 1, "N");
    chat::release_held_in(&a.conn, chat::OldChats::Send).unwrap();
    settle(&[&a, &b]);
    assert_eq!(chats(&b), [("SYNC TEST old".to_string(), vec!["SYNC TEST old q".to_string(), "SYNC TEST old a".to_string()])]);

    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut a, id) = with_old_chats(&hub);
    let b = converted(&hub, "B");
    chat::release_held_in(&a.conn, chat::OldChats::OnlyNew).unwrap();
    settle(&[&a, &b]);
    assert!(chats(&b).is_empty(), "nothing old");
    add(&mut a, id, &[l("user", "new")], &DONE);
    settle(&[&a, &b]);
    assert_eq!(chats(&b), [("SYNC TEST old".to_string(), vec!["SYNC TEST new".to_string()])]);
}
