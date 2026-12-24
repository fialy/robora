//! Sync's worst moments over real HTTP, on devices whose libraries are
//! files (so a restart is a fresh connection): a push the hub took whose
//! answer was lost, a pull cut off mid-answer, a batch applied again
//! after a restart, and an edit against a delete across three devices.
//! A proxy between the phone and the Mac's hub drops or cuts one answer.

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, read_library, read_meta_in, save_changes_in, write_meta_in};
use learning_skills_sync::{Crash, sync_once, sync_once_with};
use rusqlite::Connection;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-edge-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mac(dir: &Path) -> (Connection, HubServer) {
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path, "Test Mac", "hub-edge", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    (conn, HubServer::start(o).unwrap())
}

/// A phone whose library is a file: `open` again is a restart.
struct Phone {
    path: PathBuf,
    token: String,
}

impl Phone {
    fn new(server: &HubServer, dir: &Path, id: &str, name: &str) -> Phone {
        let addr = format!("127.0.0.1:{}", server.port);
        let p = pair(&addr, &server.new_code(), id, name).unwrap();
        let path = dir.join(format!("{id}.db"));
        let conn = open_at(&path).unwrap();
        write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&conn, Some(&p.library_id)).unwrap();
        Phone { path, token: p.token }
    }
    fn open(&self) -> Connection {
        open_at(&self.path).unwrap()
    }
    fn via(&self, addr: &str) -> HttpTransport {
        HttpTransport::new(addr, &self.token)
    }
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn edit(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.roots().iter().copied().find(|&id| lib.get(id).unwrap().title.text == title).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 3).unwrap();
}

fn delete(conn: &Connection, title: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.roots().iter().copied().find(|&id| lib.get(id).unwrap().title.text == title).unwrap();
    lib.remove(id);
    save_changes_in(conn, &mut lib, 3).unwrap();
}

fn notes(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let lib = read_library(conn).unwrap();
    let mut out: Vec<_> = lib
        .roots()
        .iter()
        .map(|&id| lib.get(id).unwrap())
        .map(|d| (d.title.text.clone(), d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>()))
        .collect();
    out.sort();
    out
}

/// The hub's log: every change id once.
fn ids_once(server: &HubServer) -> usize {
    let r = server.hub().lock().unwrap().pull(None, 100_000).unwrap();
    let mut ids: Vec<_> = r.changes.iter().map(|p| p.change.id.clone()).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "a change twice in the hub's log");
    n
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    /// This one goes through untouched (to reach a later one).
    Pass,
    /// The hub gets the request and answers; the answer never arrives.
    DropAnswer,
    /// Only the first half of the answer arrives.
    CutAnswer,
}

/// Faults queued for the proxy: (method, path prefix, fault).
type Faults = Arc<Mutex<VecDeque<(&'static str, &'static str, Fault)>>>;

/// Between a device and the hub: each request goes through, except that
/// the next ones matching a queued (method, path prefix) get its fault.
struct Proxy {
    addr: String,
    faults: Faults,
}

fn read_message(s: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut b = [0u8; 8192];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = s.read(&mut b).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&b[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
    let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
    let chunked = head.contains("transfer-encoding: chunked");
    loop {
        let body = &buf[head_end..];
        let done = match len {
            Some(n) => body.len() >= n,
            None if chunked => body.ends_with(b"0\r\n\r\n"),
            None => true,
        };
        if done {
            return Some(buf);
        }
        let n = s.read(&mut b).ok()?;
        if n == 0 {
            return Some(buf);
        }
        buf.extend_from_slice(&b[..n]);
    }
}

fn proxy(upstream: String) -> Proxy {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let faults: Faults = Arc::default();
    let f = faults.clone();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let (up, f) = (upstream.clone(), f.clone());
            std::thread::spawn(move || {
                let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
                while let Some(req) = read_message(&mut c) {
                    let line = String::from_utf8_lossy(&req[..req.iter().position(|&b| b == b'\r').unwrap_or(0)]).to_string();
                    let fault = {
                        let mut q = f.lock().unwrap();
                        let i = q.iter().position(|(m, p, _)| line.starts_with(&format!("{m} {p}")));
                        i.and_then(|i| q.remove(i)).map(|(_, _, f)| f)
                    };
                    let mut u = TcpStream::connect(&up).unwrap();
                    let _ = u.set_read_timeout(Some(Duration::from_secs(20)));
                    u.write_all(&req).unwrap();
                    let Some(answer) = read_message(&mut u) else { return };
                    match fault {
                        None | Some(Fault::Pass) => {
                            if c.write_all(&answer).is_err() {
                                return;
                            }
                        }
                        Some(Fault::DropAnswer) => {
                            let _ = c.shutdown(Shutdown::Both);
                            return;
                        }
                        Some(Fault::CutAnswer) => {
                            let _ = c.write_all(&answer[..answer.len() / 2]);
                            let _ = c.shutdown(Shutdown::Both);
                            return;
                        }
                    }
                }
            });
        }
    });
    Proxy { addr, faults }
}

impl Proxy {
    fn next(&self, method: &'static str, path: &'static str, f: Fault) {
        self.faults.lock().unwrap().push_back((method, path, f));
    }
}

#[test]
fn a_push_the_hub_took_whose_answer_was_lost_goes_once_after_a_restart() {
    let dir = scratch("lost-answer");
    let (mac_conn, server) = mac(&dir);
    let px = proxy(format!("127.0.0.1:{}", server.port));
    let phone = Phone::new(&server, &dir, "p1", "Phone");
    let conn = phone.open();
    for i in 0..3 {
        add_note(&conn, &format!("SYNC TEST lost {i}"), "text");
    }
    px.next("POST", "/v1/changes", Fault::DropAnswer);
    assert!(sync_once(&conn, &phone.via(&px.addr)).is_err(), "the answer was lost");
    let taken = ids_once(&server);
    assert!(taken >= 3, "the hub took the push: {taken}");
    drop(conn);

    // The app restarts: the changes look unsent, and go again.
    let conn = phone.open();
    assert_eq!(log::pending(&conn).unwrap().iter().filter(|(_, _, pushed)| !pushed).count(), 3, "still unsent: they go again");
    sync_once(&conn, &phone.via(&px.addr)).unwrap();
    sync_once(&conn, &phone.via(&px.addr)).unwrap();
    assert_eq!(ids_once(&server), taken, "nothing stored twice");
    assert_eq!(log::pending(&conn).unwrap().iter().filter(|(_, _, pushed)| !pushed).count(), 0, "all marked pushed");
    sync_once(&mac_conn, &LocalTransport { hub: server.hub() }).unwrap();
    assert_eq!(notes(&mac_conn), notes(&conn));
    assert_eq!(notes(&mac_conn).len(), 3);
}

#[test]
fn a_pull_cut_off_mid_answer_applies_nothing_and_moves_no_cursor() {
    let dir = scratch("cut-pull");
    let (mac_conn, server) = mac(&dir);
    for i in 0..260 {
        add_note(&mac_conn, &format!("SYNC TEST cut {i:03}"), "first\n\nsecond");
    }
    let mac_t = LocalTransport { hub: server.hub() };
    sync_once(&mac_conn, &mac_t).unwrap();
    let px = proxy(format!("127.0.0.1:{}", server.port));
    let phone = Phone::new(&server, &dir, "p1", "Phone");
    let conn = phone.open();

    // The first answer cut halfway: nothing applied, the cursor where it was.
    let before = read_meta_in(&conn, log::META_CURSOR);
    px.next("GET", "/v1/changes", Fault::CutAnswer);
    assert!(sync_once(&conn, &phone.via(&px.addr)).is_err());
    assert_eq!(notes(&conn), vec![], "a half answer applies nothing");
    assert_eq!(read_meta_in(&conn, log::META_CURSOR), before);

    // A page through, then the next one cut: the first page stays, its
    // cursor with it, and the rest comes after.
    px.next("GET", "/v1/changes", Fault::Pass);
    px.next("GET", "/v1/changes", Fault::CutAnswer);
    assert!(sync_once(&conn, &phone.via(&px.addr)).is_err(), "the second page was cut");
    let got = notes(&conn).len();
    assert!(got > 0 && got < 260, "the first page only: {got}");
    let cursor: u64 = read_meta_in(&conn, log::META_CURSOR).and_then(|c| c.parse().ok()).expect("the first page's cursor");
    assert!(cursor > 0);
    assert!(px.faults.lock().unwrap().is_empty(), "both faults were used");
    drop(conn);
    let conn = phone.open();
    sync_once(&conn, &phone.via(&px.addr)).unwrap();
    assert_eq!(notes(&conn), notes(&mac_conn));
    assert_eq!(notes(&conn).len(), 260);
}

#[test]
fn a_batch_applied_then_applied_again_after_a_restart_changes_nothing() {
    let dir = scratch("twice");
    let (mac_conn, server) = mac(&dir);
    let mac_t = LocalTransport { hub: server.hub() };
    for i in 0..5 {
        add_note(&mac_conn, &format!("SYNC TEST twice {i}"), "one\n\ntwo");
    }
    sync_once(&mac_conn, &mac_t).unwrap();
    let addr = format!("127.0.0.1:{}", server.port);
    let phone = Phone::new(&server, &dir, "p1", "Phone");
    let conn = phone.open();
    // Applied, then the app dies before the cursor moves.
    let before = read_meta_in(&conn, log::META_CURSOR);
    let _ = sync_once_with(&conn, &phone.via(&addr), Some(Crash::AfterApply));
    let applied = notes(&conn);
    assert_eq!(applied.len(), 5);
    assert_eq!(read_meta_in(&conn, log::META_CURSOR), before, "the cursor didn't move: the batch comes again");
    drop(conn);

    let conn = phone.open();
    sync_once(&conn, &phone.via(&addr)).unwrap();
    assert_eq!(notes(&conn), applied, "the same batch again: no note twice, no block twice");
    // And an edit after it still comes through, once.
    edit(&mac_conn, "SYNC TEST twice 2", "one!\n\ntwo");
    sync_once(&mac_conn, &mac_t).unwrap();
    sync_once(&conn, &phone.via(&addr)).unwrap();
    assert_eq!(notes(&conn), notes(&mac_conn));
    let n = notes(&conn).into_iter().find(|(t, _)| t == "SYNC TEST twice 2").unwrap().1;
    assert_eq!(n, ["one!", "two"]);
    ids_once(&server);
}

/// A deletes a note, B edits it without having seen the delete, the Mac
/// is the third device: in either order, the edit wins on all three.
#[test]
fn an_edit_against_a_delete_across_three_devices_keeps_the_edit_everywhere() {
    for delete_first in [true, false] {
        let dir = scratch(if delete_first { "edit-delete-a" } else { "edit-delete-b" });
        let (mac_conn, server) = mac(&dir);
        let mac_t = LocalTransport { hub: server.hub() };
        add_note(&mac_conn, "SYNC TEST contested", "kept\n\ntext");
        sync_once(&mac_conn, &mac_t).unwrap();
        let addr = format!("127.0.0.1:{}", server.port);
        let (a, b) = (Phone::new(&server, &dir, "pa", "Phone A"), Phone::new(&server, &dir, "pb", "Phone B"));
        let (ca, cb) = (a.open(), b.open());
        sync_once(&ca, &a.via(&addr)).unwrap();
        sync_once(&cb, &b.via(&addr)).unwrap();

        delete(&ca, "SYNC TEST contested");
        edit(&cb, "SYNC TEST contested", "kept\n\nedited on B");
        if delete_first {
            sync_once(&ca, &a.via(&addr)).unwrap();
            sync_once(&cb, &b.via(&addr)).unwrap();
        } else {
            sync_once(&cb, &b.via(&addr)).unwrap();
            sync_once(&ca, &a.via(&addr)).unwrap();
        }
        for _ in 0..2 {
            sync_once(&mac_conn, &mac_t).unwrap();
            sync_once(&ca, &a.via(&addr)).unwrap();
            sync_once(&cb, &b.via(&addr)).unwrap();
        }
        let want = vec![("SYNC TEST contested".to_string(), vec!["kept".to_string(), "edited on B".to_string()])];
        assert_eq!(notes(&mac_conn), want, "the Mac (delete first: {delete_first})");
        assert_eq!(notes(&ca), want, "phone A (delete first: {delete_first})");
        assert_eq!(notes(&cb), want, "phone B (delete first: {delete_first})");
        ids_once(&server);
    }
}
