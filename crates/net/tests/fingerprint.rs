//! The hub's log fingerprint over HTTP (restore-cursor-check.md; the
//! owner's yes, 2026-12-23): each row of a pull's answer carries its `fp`,
//! the device sends the one at its cursor as `after_fp`, and a log put
//! back and grown again in another order tells it to start over even with
//! the same change at its seq (wide seed 11). A device or hub from before
//! the fingerprint goes on as before.

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::change::Change;
use learning_skills_store::{log, open_at, save_changes_in, write_meta_in};
use learning_skills_sync::{Cursor, StartOver, Transport, sync_once};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-fingerprint-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(path: &Path, lib_id: &str) -> HubServer {
    let mut o = Options::new(path.to_path_buf(), "Test Mac", "hub-1", lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    HubServer::start(o).unwrap()
}

fn raw_get(addr: &str, target: &str, token: &str) -> (u16, serde_json::Value) {
    use std::io::{Read, Write};
    let mut c = std::net::TcpStream::connect(addr).unwrap();
    write!(c, "GET {target} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nX-Protocol: 1\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    let status = out.split(' ').nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    (status, serde_json::from_str(body).unwrap_or(serde_json::Value::Null))
}

/// The Mac with three notes on its hub, a phone paired; then the hub's
/// file put back from before any of them, and the same changes pushed
/// again with the first two the other way round, the last at its seq.
/// The phone had read the whole log: its cursor, the change's id there
/// and the fingerprint it was given.
struct Regrown {
    dir: PathBuf,
    server: HubServer,
    token: String,
    cursor: (u64, String, String),
}

fn regrown(name: &str) -> Regrown {
    let dir = scratch(name);
    let path = dir.join("library.db");
    let mac = open_at(&path).unwrap();
    write_meta_in(&mac, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&mac, None).unwrap();
    let lib_id = log::library_id(&mac);
    let server = start(&path, &lib_id);
    let addr = format!("127.0.0.1:{}", server.port);
    let token = pair(&addr, &server.new_code(), "p1", "Phone").unwrap().token;
    mac.execute("VACUUM INTO ?", [dir.join("backup.db").to_str().unwrap()]).unwrap();
    let mut lib = Library::new();
    for t in ["SYNC TEST a", "SYNC TEST b", "SYNC TEST c"] {
        let id = lib.add_for_tests(t, None);
        lib.get_mut(id).unwrap().blocks = from_markdown(t);
        lib.mark_dirty(id);
        save_changes_in(&mac, &mut lib, 1).unwrap();
    }
    sync_once(&mac, &LocalTransport { hub: server.hub() }).unwrap();
    let all = HttpTransport::new(&addr, &token).pull(None, 100).unwrap();
    let last = all.changes.last().unwrap();
    let cursor = (last.seq, last.change.id.clone(), all.fps.get(&last.seq).cloned().expect("a fingerprint in the answer"));
    let changes: Vec<Change> = all.changes.iter().map(|p| p.change.clone()).collect();
    server.stop();
    drop(mac);
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    std::fs::copy(dir.join("backup.db"), &path).unwrap();
    let server = start(&path, &lib_id);
    let mut again = changes.clone();
    again.swap(0, 1);
    assert_ne!(again[0].id, changes[0].id);
    LocalTransport { hub: server.hub() }.push(&again).unwrap();
    Regrown { dir, server, token, cursor }
}

impl Regrown {
    fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.server.port)
    }
}

impl Drop for Regrown {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Each row of the answer carries its fingerprint, as the hub keeps it;
/// the client reads them into the answer.
#[test]
fn a_pull_answer_carries_each_rows_fingerprint() {
    let r = regrown("answer");
    let (st, v) = raw_get(&r.addr(), "/v1/changes?limit=100", &r.token);
    assert_eq!(st, 200);
    let hub = r.server.hub();
    for c in v["changes"].as_array().unwrap() {
        let seq = c["seq"].as_u64().unwrap();
        assert_eq!(c["fp"].as_str().map(str::to_string), hub.lock().unwrap().fp_at(seq).unwrap(), "seq {seq}");
    }
    let answer = HttpTransport::new(&r.addr(), &r.token).pull(None, 100).unwrap();
    assert_eq!(answer.fps.len(), answer.changes.len());
}

/// Seed 11 over HTTP: the same change at the phone's seq, the log before
/// it in another order. With its fingerprint the phone is told to start
/// over; by the id alone (an older phone) it isn't (the gap, pinned).
#[test]
fn a_regrown_log_tells_a_device_with_its_fingerprint_to_start_over() {
    let r = regrown("start-over");
    let t = HttpTransport::new(&r.addr(), &r.token);
    let (seq, id, fp) = &r.cursor;
    let with = Cursor { after_fp: Some(fp.clone()), ..Cursor::at(*seq, id) };
    let answer = t.pull_from(&with, 100).unwrap();
    assert_eq!(answer.start_over, Some(StartOver::WentBack));
    assert!(answer.changes.is_empty());
    assert_eq!(t.pull_from(&Cursor::at(*seq, id), 100).unwrap().start_over, None, "the id alone can't tell");
    let now = r.server.hub().lock().unwrap().fp_at(*seq).unwrap().unwrap();
    let fine = Cursor { after_fp: Some(now), ..Cursor::at(*seq, id) };
    assert_eq!(t.pull_from(&fine, 100).unwrap().start_over, None, "this log's own fingerprint");
}

/// A fingerprint is checked as it comes: 64 lowercase hex digits. A key
/// the hub doesn't know is ignored, as an older hub ignores `after_fp`.
#[test]
fn a_bad_fingerprint_is_refused_and_an_unknown_key_ignored() {
    let r = regrown("bad-fp");
    let (seq, id, _) = &r.cursor;
    for bad in ["%00", &"a".repeat(63), &"A".repeat(64), &"g".repeat(64), &"a".repeat(65)] {
        let (st, _) = raw_get(&r.addr(), &format!("/v1/changes?after={seq}&after_id={id}&after_fp={bad}"), &r.token);
        assert_eq!(st, 400, "{bad}");
    }
    let (st, _) = raw_get(&r.addr(), "/v1/changes?after=1&not_a_key_any_hub_knows=1", &r.token);
    assert_eq!(st, 200);
}
