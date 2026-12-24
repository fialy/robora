//! A push sent chunked (no Content-Length), as a client other than ours
//! may send one: over the hub's 2 MiB it's 413 `too_big`, as one with a
//! Content-Length is (and as the hosted server answers), so sync keeps
//! that note back and the round carries on with the others. A 400 would
//! end every round. Every library here is temporary.

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, PROTOCOL, PROTOCOL_HEADER, pair};
use learning_skills_store::{log, open_at, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Change, PullResult, PushResult, Transport, TransportError, sync_once};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-chunked-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mac(dir: &Path) -> (Connection, HubServer) {
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path, "Test Mac", "hub-chunked", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    (conn, HubServer::start(o).unwrap())
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn titles(conn: &Connection) -> Vec<String> {
    let lib = read_library(conn).unwrap();
    let mut t: Vec<String> = lib.roots().iter().map(|&id| lib.get(id).unwrap().title.text.clone()).collect();
    t.sort();
    t
}

/// Our transport, but each push sent chunked; what the hub answered to
/// each push is kept.
struct Chunked {
    http: HttpTransport,
    url: String,
    token: String,
    answers: std::cell::RefCell<Vec<(u16, String)>>,
}

impl Transport for Chunked {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        let body = serde_json::to_vec(&json!({ "changes": changes.iter().map(Change::to_json).collect::<Vec<_>>() })).unwrap();
        // A reader, and no Content-Length set: ureq sends it chunked.
        let r = ureq::post(&self.url)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Content-Type", "application/json")
            .send(std::io::Cursor::new(body));
        let (status, v): (u16, Value) = match r {
            Ok(r) => (r.status(), r.into_json().unwrap()),
            Err(ureq::Error::Status(s, r)) => (s, r.into_json().unwrap_or_default()),
            Err(e) => return Err(TransportError::Permanent(e.to_string())),
        };
        let code = v.get("error").and_then(Value::as_str).unwrap_or_default().to_string();
        self.answers.borrow_mut().push((status, code.clone()));
        match status {
            200 => Ok(PushResult {
                stale: v.get("stale").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                acked: None,
            }),
            413 => Err(TransportError::TooBig(code)),
            _ => Err(TransportError::Permanent(format!("{status} {code}"))),
        }
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.http.pull(after, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        self.http.pull_from(from, limit)
    }
}

#[test]
fn a_chunked_push_over_2_mib_is_413_and_the_round_carries_on() {
    let dir = scratch("over");
    let (mac_conn, server) = mac(&dir);
    let addr = format!("127.0.0.1:{}", server.port);
    let p = pair(&addr, &server.new_code(), "p1", "Phone").unwrap();
    let conn = open_at(&dir.join("phone.db")).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Phone").unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    add_note(&conn, "SYNC TEST small", "A short one.");
    add_note(&conn, "SYNC TEST huge", &"word ".repeat(600_000));
    add_note(&conn, "SYNC TEST also small", "Another short one.");
    let t = Chunked { http: HttpTransport::new(&addr, &p.token), url: format!("http://{addr}/v1/changes"), token: p.token.clone(), answers: Default::default() };

    let report = sync_once(&conn, &t).expect("the round carries on");
    let answers = t.answers.borrow().clone();
    assert!(answers.contains(&(413, "too_big".into())), "the over-size push: {answers:?}");
    assert!(answers.iter().any(|(s, _)| *s == 200), "the others went: {answers:?}");
    assert_eq!(report.too_big.len(), 1, "the huge note kept back: {:?}", report.too_big);
    sync_once(&mac_conn, &LocalTransport { hub: server.hub() }).unwrap();
    assert_eq!(titles(&mac_conn), ["SYNC TEST also small", "SYNC TEST small"]);
    // Kept here, unsent, to go once it's shorter.
    assert!(log::pending(&conn).unwrap().iter().any(|(_, _, pushed)| !pushed), "the huge note's change was dropped");
    let _ = std::fs::remove_dir_all(&dir);
}
