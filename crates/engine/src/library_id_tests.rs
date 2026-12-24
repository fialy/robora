//! What a pushed change's `library_id` does today (made-up data only):
//! the hub files a change under its own library, the one its token was
//! given for, and never reads the change's own. These pin today's
//! behaviour for the design note (docs/design/library-id-check.md); a
//! refusal changes them only once the owner says so.

use super::*;
use learning_skills_net::{HubServer, Options};
use learning_skills_sync::Change;

/// A Mac's hub on loopback over its own made-up library.
fn hub(name: &str) -> (HubServer, String) {
    let dir = std::env::temp_dir().join(format!("lsa-libid-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let library = log::library_id(&conn);
    let mut o = Options::new(path, "Test Mac", &log::new_uid(), &library);
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    (HubServer::start(o).unwrap(), library)
}

/// The libraries the changes on a hub say they're from.
fn stamped(server: &HubServer) -> Vec<String> {
    let (rows, _) = server.hub().lock().unwrap().pull_rows(None, 1000).unwrap();
    let mut ids: Vec<String> = rows.iter().map(|(_, json)| serde_json::from_str::<serde_json::Value>(json).unwrap()["library_id"].as_str().unwrap().to_string()).collect();
    ids.sort();
    ids.dedup();
    ids
}

#[test]
fn the_hub_takes_a_change_stamped_with_another_library() {
    let mut hub = learning_skills_hub::Hub::in_memory("library-a");
    let c = Change::new("c1".into(), "dev".into(), "Phone".into(), "1.0.dev".into(), "library-b".into(), learning_skills_store::change::Op::NoteRenamed { uid: "u1".into(), title: "SYNC TEST".into() });
    let r = hub.push(&[c]).unwrap();
    assert!(r.stale.is_empty(), "nothing refused");
    let (rows, _) = hub.pull_rows(None, 10).unwrap();
    assert_eq!(rows.len(), 1, "taken into library-a's log");
    assert!(rows[0].1.contains("\"library_id\":\"library-b\""), "and kept as it came: {}", rows[0].1);
}

#[test]
fn a_device_paired_with_another_library_keeps_its_first_library_s_id() {
    let (a, lib_a) = hub("a");
    let (b, lib_b) = hub("b");
    assert_ne!(lib_a, lib_b);
    let phone = crate::blocks_tests::engine("libid-phone");

    let p = phone.pair("127.0.0.1".into(), a.port, a.new_code()).unwrap();
    phone.create_note(None, "SYNC TEST on A".into()).unwrap();
    phone.sync_once("127.0.0.1".into(), a.port, p.token, true, 400).unwrap();
    assert_eq!(phone.with(|s| Ok(log::library_id(&s.conn))).unwrap(), lib_a);

    // Another Mac, another library: the pairing doesn't change the id
    // the device stamps on its changes (`enable_sync` does nothing once
    // sync is on), though hub-went-back.md says it's overwritten.
    let p = phone.pair("127.0.0.1".into(), b.port, b.new_code()).unwrap();
    assert_eq!(phone.with(|s| Ok(log::library_id(&s.conn))).unwrap(), lib_a, "still A's");
    phone.create_note(None, "SYNC TEST on B".into()).unwrap();
    let r = phone.sync_once("127.0.0.1".into(), b.port, p.token, true, 400).unwrap();
    assert!(r.pushed > 0, "B took them: {r:?}");

    // B's log now holds this phone's notes (its old ones restated, its
    // new one), every one stamped with A's library, beside B's own.
    let on_b = stamped(&b);
    assert!(on_b.contains(&lib_a), "A's id on B: {on_b:?}");
    let titles: Vec<String> = b.hub().lock().unwrap().pull_rows(None, 1000).unwrap().0.into_iter().map(|(_, j)| j).filter(|j| j.contains("SYNC TEST on")).collect();
    assert!(titles.iter().any(|j| j.contains("SYNC TEST on A")), "the note made for A went to B too");
}

/// A hub refusing every push for good, as the 409 `wrong_library` that
/// docs/design/library-id-check.md proposes reaches a client from before
/// it (`status_error`'s fallback: `TransportError::Permanent`).
struct RefusesPushes(learning_skills_hub::testing::FakeTransport);

impl learning_skills_sync::Transport for RefusesPushes {
    fn push(&self, _: &[Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
        Err(learning_skills_sync::TransportError::Permanent("HTTP 409: this hub holds another library".into()))
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        self.0.pull(after, limit)
    }
}

/// What the proposal's step 4 rests on, with today's client: a push the
/// hub refuses for good fails the round, marks nothing pushed, stores
/// nothing on the hub and leaves the cursor; once the hub takes pushes
/// again, everything that waited goes.
#[test]
fn a_push_refused_for_good_marks_nothing_pushed_and_loses_nothing() {
    let (phone, mac, pt, _) = crate::blocks_tests::pair();
    let n = phone.create_note(None, "SYNC TEST wrong library".into()).unwrap();
    phone.set_markdown(n.clone(), "kept until it can go".into()).unwrap();
    let state = |e: &Engine| -> (i64, Option<String>, Option<String>) {
        e.with(|s| {
            let waiting: i64 = s.conn.query_row("SELECT count(*) FROM pending_changes WHERE pushed = 0", [], |r| r.get(0))?;
            Ok((waiting, learning_skills_store::read_meta_in(&s.conn, log::META_CURSOR), learning_skills_store::read_meta_in(&s.conn, log::META_CURSOR_ID)))
        })
        .unwrap()
    };
    let before = state(&phone);
    assert!(before.0 > 0, "the note's changes wait");
    let hub_before = pt.hub.lock().unwrap().pull(None, 10_000).unwrap().changes.len();

    let refusing = RefusesPushes(learning_skills_hub::testing::FakeTransport::new(pt.hub.clone()));
    assert!(phone.sync_via(&refusing, true, 800).is_err(), "the round fails");
    assert_eq!(state(&phone), before, "nothing marked pushed, and the cursor where it was");
    assert_eq!(pt.hub.lock().unwrap().pull(None, 10_000).unwrap().changes.len(), hub_before, "nothing stored");

    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(state(&phone).0, 0, "all of it went once the hub took it");
    mac.sync();
    assert_eq!(mac.texts(&n), ["kept until it can go"]);
}
