//! Study sessions in sync: a session belongs to the device that started
//! it, reaches every other device read-only, and a change from a newer
//! build stops a pull without the cursor passing it.

mod common;

use common::*;
use learning_skills_hub::testing::fake_hub;
use learning_skills_hub::{Hub, SqliteStorage};
use learning_skills_store::study::{self as st};
use learning_skills_store::{log, read_meta_in};
use learning_skills_sync::{Event, SyncError, apply_remote, sync_once};
use rusqlite::{Connection, params};
use std::sync::{Arc, Mutex};

/// A device's sessions: (uid, name, ended, paused_at, owner's name, the
/// keys of its visits).
type Shown = (String, String, Option<i64>, Option<i64>, Option<String>, Vec<String>);

fn sessions(d: &Device) -> Vec<Shown> {
    let log = st::load_study_in(&d.conn);
    let mut out: Vec<Shown> = log
        .sessions
        .iter()
        .map(|s| {
            let uid: String = d.conn.query_row("SELECT uid FROM study_sessions WHERE id = ?", [s.id], |r| r.get(0)).unwrap();
            let keys = log.items.get(&s.id).into_iter().flatten().map(|i| format!("{}:{}", i.kind, i.key)).collect();
            (uid, s.name.clone(), s.ended, s.paused_at, log.owners.get(&s.id).cloned(), keys)
        })
        .collect();
    out.sort();
    out
}

fn session_id(d: &Device, uid: &str) -> i64 {
    d.conn.query_row("SELECT id FROM study_sessions WHERE uid = ?", [uid], |r| r.get(0)).unwrap()
}

fn uid_of(d: &Device, id: i64) -> String {
    d.conn.query_row("SELECT uid FROM study_sessions WHERE id = ?", [id], |r| r.get(0)).unwrap()
}

#[test]
fn a_session_started_paused_renamed_and_stopped_shows_the_same_on_the_other_device() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Neovim"), Device::new(&hub, "Mac"));
    let note = a.create("SYNC TEST study", None, "x");
    let id = st::start_session_in(&a.conn, "Rust", 1000).unwrap();
    st::add_study_item_in(&a.conn, id, 1001, "note", "rust-1", "Rust").unwrap();
    st::add_study_item_in(&a.conn, id, 1002, "file", "book.pdf", "book.pdf").unwrap();
    st::pause_session_in(&a.conn, id, 1100).unwrap();
    a.sync();
    let r = b.sync();
    assert!(r.events.contains(&Event::StudyChanged), "{:?}", r.events);
    let uid = uid_of(&a, id);
    let on_b = sessions(&b);
    assert_eq!(on_b, [(uid.clone(), "Rust".into(), None, Some(1100), Some("Neovim".into()), vec!["note:rust-1".into(), "file:book.pdf".into()])]);
    assert!(st::open_session_in(&b.conn).unwrap().is_none(), "another device's: never B's open session");

    st::resume_session_in(&a.conn, id, 1200).unwrap();
    st::rename_session_in(&a.conn, id, "Rust, chapter 2").unwrap();
    st::end_session_in(&a.conn, id, 1300).unwrap();
    a.sync();
    b.sync();
    let on_b = sessions(&b);
    assert_eq!((on_b[0].1.as_str(), on_b[0].2, on_b[0].3), ("Rust, chapter 2", Some(1300), None));
    let paused_ms: i64 = b.conn.query_row("SELECT paused_ms FROM study_sessions WHERE uid = ?", [&uid], |r| r.get(0)).unwrap();
    assert_eq!(paused_ms, 100_000);
    // A's own view: its session, owned here.
    assert_eq!(sessions(&a)[0].4, None);
    assert!(b.title(&note).is_some(), "notes sync alongside");
}

#[test]
fn applying_the_same_changes_again_or_out_of_order_changes_nothing() {
    let hub = fake_hub(LIBRARY);
    let (a, b) = (Device::new(&hub, "Neovim"), Device::new(&hub, "Mac"));
    let id = st::start_session_in(&a.conn, "Graphs", 1000).unwrap();
    st::add_study_item_in(&a.conn, id, 1001, "note", "g-1", "Graphs").unwrap();
    st::rename_session_in(&a.conn, id, "Graphs 1").unwrap();
    st::rename_session_in(&a.conn, id, "Graphs 2").unwrap();
    let payloads: Vec<String> =
        log::pending(&a.conn).unwrap().into_iter().map(|(c, _, _)| c.to_json()).collect();
    assert_eq!(payloads.len(), 4, "started, visited, two renames");
    // Out of order: the visit and the newest rename before the session,
    // then everything again, and the older rename last.
    for i in [1, 3, 0, 1, 3, 0, 2] {
        apply_remote(&b.conn, &payloads[i]).unwrap();
    }
    let on_b = sessions(&b);
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].1, "Graphs 2", "the older rename (rev 1) lost to rev 2");
    assert_eq!(on_b[0].5, ["note:g-1"], "one visit");
    // The same visit under another change id: still one.
    let again = payloads[1].replacen(&log::pending(&a.conn).unwrap()[1].0.id, "another-change-id", 1);
    apply_remote(&b.conn, &again).unwrap();
    assert_eq!(sessions(&b)[0].5, ["note:g-1"]);
}

#[test]
fn a_running_session_from_another_device_is_never_ended_here() {
    let hub = fake_hub(LIBRARY);
    let (a, b) = (Device::new(&hub, "Neovim"), Device::new(&hub, "Mac"));
    // Started on A 13 hours ago, still running.
    let started = learning_skills_store::now() - 13 * 3600;
    let id = st::start_session_in(&a.conn, "Long one", started).unwrap();
    a.sync();
    b.sync();
    let on_b = session_id(&b, &uid_of(&a, id));
    assert!(st::open_session_in(&b.conn).unwrap().is_none());
    // B's own start, pause and stop touch only B's own session.
    let mine = st::start_session_in(&b.conn, "B's", learning_skills_store::now()).unwrap();
    assert_eq!(st::open_session_in(&b.conn).unwrap().map(|s| s.id), Some(mine));
    st::end_session_in(&b.conn, mine, learning_skills_store::now()).unwrap();
    st::end_session_in(&b.conn, on_b, learning_skills_store::now()).unwrap();
    b.sync();
    a.sync();
    let ended = |d: &Device, id: i64| -> Option<i64> {
        d.conn.query_row("SELECT ended FROM study_sessions WHERE id = ?", [id], |r| r.get(0)).unwrap()
    };
    assert_eq!(ended(&b, on_b), None, "B never ends A's session");
    assert_eq!(ended(&a, id), None, "and nothing came back to end it on A");
    assert_eq!(sessions(&a).len(), 2, "B's session reached A");
}

/// A hub in a file, so a test can write a row straight into its log as a
/// newer build would have pushed it.
struct FileHub {
    hub: learning_skills_hub::SharedHub,
    path: std::path::PathBuf,
}

impl FileHub {
    fn new(name: &str) -> FileHub {
        let path = std::env::temp_dir().join(format!("lsa-hub-{name}-{}-{}.db", std::process::id(), learning_skills_core::block::random_block_id()));
        let storage = SqliteStorage::open(&path).unwrap();
        FileHub { hub: Arc::new(Mutex::new(Hub::new(Box::new(storage), "local", LIBRARY))), path }
    }

    fn insert_raw(&self, change_id: &str, payload: &str) -> u64 {
        let c = Connection::open(&self.path).unwrap();
        c.execute(
            "INSERT INTO hub_log(change_id, user_id, library_id, uid, payload, created_at) VALUES (?, 'local', ?, '', ?, 0)",
            params![change_id, LIBRARY, payload],
        )
        .unwrap();
        c.last_insert_rowid() as u64
    }

    fn set_payload(&self, seq: u64, payload: &str) {
        Connection::open(&self.path).unwrap().execute("UPDATE hub_log SET payload = ? WHERE seq = ?", params![payload, seq as i64]).unwrap();
    }
}

impl Drop for FileHub {
    fn drop(&mut self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.path.display()));
        }
    }
}

#[test]
fn a_change_from_a_newer_build_stops_the_pull_without_passing_it() {
    let h = FileHub::new("unknown");
    let (mut a, b) = (Device::new(&h.hub, "Mac"), Device::new(&h.hub, "Neovim"));
    let first = a.create("SYNC TEST first", None, "one");
    a.sync();
    // A newer build's change, then another note after it.
    let future = log::pending(&a.conn).unwrap();
    assert!(future.is_empty());
    let template = learning_skills_store::change::Change::new(
        "future-1".into(),
        "newer-device".into(),
        "iPad".into(),
        "0009999999999999.000000.newer-device".into(),
        LIBRARY.into(),
        learning_skills_store::change::Op::NoteRenamed { uid: first.clone(), title: "renamed by a newer build".into() },
    );
    let unknown = template.to_json().replace("\"NoteRenamed\"", "\"FlashcardAdded\"");
    let seq = h.insert_raw("future-1", &unknown);
    let third = a.create("SYNC TEST third", None, "three");
    // A's push goes first, so the third note reaches the hub; then A's
    // own pull stops at the newer change too.
    assert!(matches!(sync_once(&a.conn, &a.t), Err(SyncError::UpdateNeeded(_))));
    assert!(log::pending(&a.conn).unwrap().iter().all(|(_, _, pushed)| *pushed), "the third note was taken");

    let err = sync_once(&b.conn, &b.t).unwrap_err();
    assert!(matches!(&err, SyncError::UpdateNeeded(t) if t == "FlashcardAdded"), "{err:?}");
    assert!(b.title(&first).is_some(), "what came before it is applied");
    assert!(b.title(&third).is_none(), "nothing after it");
    let cursor = read_meta_in(&b.conn, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok()).unwrap();
    assert_eq!(cursor, seq - 1, "the cursor waits before it");
    // Again: the same place.
    assert!(matches!(sync_once(&b.conn, &b.t), Err(SyncError::UpdateNeeded(_))));
    assert_eq!(read_meta_in(&b.conn, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok()), Some(seq - 1));
    // "Updated": the change now reads (as a build that knows the type
    // would read it), and the pull goes on from there.
    h.set_payload(seq, &template.to_json());
    b.sync();
    assert_eq!(b.title(&first).as_deref(), Some("renamed by a newer build"));
    assert!(b.title(&third).is_some());
}

#[test]
fn the_hub_hands_out_a_change_it_cannot_read_unchanged() {
    let h = FileHub::new("raw");
    let payload = r#"{"v":1,"id":"x","op":{"type":"FlashcardAdded"}}"#;
    let seq = h.insert_raw("x", payload);
    let (rows, more) = h.hub.lock().unwrap().pull_rows(None, 10).unwrap();
    assert_eq!(rows, [(seq, payload.to_string())]);
    assert!(!more);
    let r = h.hub.lock().unwrap().pull(None, 10).unwrap();
    assert_eq!((r.changes.len(), r.next_cursor, r.stopped.as_deref()), (0, 0, Some("FlashcardAdded")));
}

#[test]
fn an_unreadable_change_stops_the_pull_too() {
    let h = FileHub::new("unreadable");
    let (mut a, b) = (Device::new(&h.hub, "Mac"), Device::new(&h.hub, "Neovim"));
    let first = a.create("SYNC TEST first", None, "one");
    a.sync();
    // A known type with a field missing: as a newer build might write it.
    let seq = h.insert_raw("bad-1", r#"{"v":1,"id":"bad-1","device":"x","uid":"u","hlc":"1.0.x","library_id":"lib-1","enc":"none","op":{"type":"NoteRenamed","uid":"u"}}"#);
    let third = a.create("SYNC TEST third", None, "three");
    assert!(matches!(sync_once(&a.conn, &a.t), Err(SyncError::UpdateNeeded(_))));
    let err = sync_once(&b.conn, &b.t).unwrap_err();
    assert!(matches!(&err, SyncError::UpdateNeeded(t) if t == "unreadable change"), "{err:?}");
    assert!(b.title(&first).is_some() && b.title(&third).is_none());
    assert_eq!(read_meta_in(&b.conn, log::META_CURSOR).and_then(|s| s.parse::<u64>().ok()), Some(seq - 1), "the cursor waits before it");
}
