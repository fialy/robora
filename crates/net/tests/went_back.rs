//! The Mac's hub over HTTP after its `library.db` was restored from a
//! backup (hub-went-back.md; the owner's yes, 2026-12-22). A device that
//! sends the id of the change at its cursor is told to start over; an
//! older one past the log's end is told to update its app (426).

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, save_changes_in, write_meta_in};
use learning_skills_sync::{Cursor, StartOver, Transport, TransportError, sync_once};
use rusqlite::Connection;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-went-back-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(path: &Path, lib_id: &str) -> HubServer {
    let mut o = Options::new(path.to_path_buf(), "Test Mac", "hub-1", lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    HubServer::start(o).unwrap()
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = learning_skills_store::read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 1).unwrap();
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

/// The Mac, paired with a phone; the Mac's notes on its hub; then a backup
/// of its file, a note after it, and the backup put back. The phone had
/// read the change after the backup: its cursor and that change's id.
struct Restored {
    dir: PathBuf,
    server: HubServer,
    token: String,
    cursor: (u64, String),
}

fn restored(name: &str) -> Restored {
    let dir = scratch(name);
    let path = dir.join("library.db");
    let mac = open_at(&path).unwrap();
    let mut lib = Library::new();
    let a = lib.add_for_tests("On the Mac", None);
    lib.get_mut(a).unwrap().blocks = from_markdown("mac text");
    lib.mark_dirty(a);
    save_changes_in(&mac, &mut lib, 1).unwrap();
    write_meta_in(&mac, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&mac, None).unwrap();
    let lib_id = log::library_id(&mac);
    let server = start(&path, &lib_id);
    let addr = format!("127.0.0.1:{}", server.port);
    let token = pair(&addr, &server.new_code(), "p1", "Phone").unwrap().token;
    sync_once(&mac, &LocalTransport { hub: server.hub() }).unwrap();
    mac.execute("VACUUM INTO ?", [dir.join("backup.db").to_str().unwrap()]).unwrap();
    add_note(&mac, "After the backup", "lost by the restore");
    sync_once(&mac, &LocalTransport { hub: server.hub() }).unwrap();
    let t = HttpTransport::new(&addr, &token);
    let all = t.pull(None, 100).unwrap();
    let last = all.changes.last().unwrap();
    let cursor = (last.seq, last.change.id.clone());
    server.stop();
    drop(mac);
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    std::fs::copy(dir.join("backup.db"), &path).unwrap();
    let server = start(&path, &lib_id);
    Restored { dir, server, token, cursor }
}

impl Restored {
    fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.server.port)
    }
    fn transport(&self) -> HttpTransport {
        HttpTransport::new(&self.addr(), &self.token)
    }
}

impl Drop for Restored {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_hello_says_it_tells_a_device_to_start_over() {
    let r = restored("hello");
    let (st, v) = raw_get(&r.addr(), "/v1/hello", "");
    assert_eq!((st, &v["went_back"]), (200, &serde_json::json!(1)));
}

/// A device that read past the backup is told to start over, and given
/// none of the log meanwhile; one whose cursor is still in it pulls as
/// before.
#[test]
fn a_device_that_read_past_the_backup_is_told_to_start_over() {
    let r = restored("start-over");
    let t = r.transport();
    let (seq, id) = &r.cursor;
    let answer = t.pull_from(&Cursor::at(*seq, id), 100).unwrap();
    assert_eq!(answer.start_over, Some(StartOver::WentBack));
    assert!(answer.changes.is_empty());
    let from_start = t.pull_from(&Cursor::default(), 100).unwrap();
    assert_eq!(from_start.start_over, None);
    let first = &from_start.changes[0];
    let again = t.pull_from(&Cursor::at(first.seq, &first.change.id), 100).unwrap();
    assert_eq!(again.start_over, None, "a cursor still in the log");
}

/// An older device sends no change id: past the log's end, it's told to
/// update its app (which every build shows as such), not answered with
/// nothing as if it were up to date.
#[test]
fn an_older_device_past_the_end_is_told_to_update() {
    let r = restored("older");
    let t = r.transport();
    assert_eq!(t.pull(Some(r.cursor.0), 100).unwrap_err(), TransportError::UpgradeRequired);
    let (st, v) = raw_get(&r.addr(), &format!("/v1/changes?after={}", r.cursor.0), &r.token);
    assert_eq!((st, v["error"].as_str()), (426, Some("upgrade_required")), "{v}");
    assert!(t.pull(Some(1), 100).is_ok(), "a cursor in the log pulls as before");
}

/// The change id is checked as it comes: only a short id of plain
/// characters.
#[test]
fn a_bad_change_id_is_refused() {
    let r = restored("bad-id");
    for bad in ["%00", &"a".repeat(200), "a%20b", "a%2Fb"] {
        let (st, _) = raw_get(&r.addr(), &format!("/v1/changes?after=1&after_id={bad}"), &r.token);
        assert_eq!(st, 400, "{bad}");
    }
}
