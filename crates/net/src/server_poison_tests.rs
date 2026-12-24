//! A request whose handler panics (hub-poisoned-lock): that request is
//! answered 500, nothing of it is kept, and the next device's push and
//! pull work, however the hub's or the database's lock was left.

use super::*;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::testing::Tripwire;
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use crate::HttpTransport;
use learning_skills_sync::sync_once;
use std::sync::atomic::{AtomicBool, Ordering};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-poison-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db")
}

/// The Mac's hub, its log behind a tripwire: set, the next push panics
/// half-way through.
fn hub(name: &str) -> (HubServer, String, Arc<AtomicBool>, PathBuf) {
    let path = scratch(name);
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let trip = Arc::new(AtomicBool::new(false));
    let storage = Tripwire { inner: Box::new(SqliteStorage::open(&path).unwrap()), trip: trip.clone() };
    let h = HubServer::start_with(o, Some(Box::new(storage))).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (h, addr, trip, path)
}

fn phone(h: &HubServer, addr: &str, name: &str) -> (Connection, String) {
    let p = crate::pair(addr, &h.new_code(), name, name).unwrap();
    let conn = open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    (conn, p.token)
}

fn add_note(conn: &Connection, title: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown("Text.");
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn titles(conn: &Connection) -> Vec<String> {
    let lib = read_library(conn).unwrap();
    let mut t: Vec<String> = lib.roots().iter().map(|&id| lib.get(id).unwrap().title.text.clone()).collect();
    t.sort();
    t
}

/// `POST /v1/changes` by hand: its status.
fn push_raw(addr: &str, token: &str, payloads: &[String]) -> u16 {
    use std::io::{Read, Write};
    let body = serde_json::json!({ "changes": payloads }).to_string();
    let mut c = std::net::TcpStream::connect(addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let head = format!(
        "POST /v1/changes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n{PROTOCOL_HEADER}: {PROTOCOL}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    c.write_all(head.as_bytes()).unwrap();
    c.write_all(body.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// What another connection to the Mac's database sees in the hub's log.
fn on_disk(path: &Path) -> i64 {
    Connection::open(path).unwrap().query_row("SELECT COUNT(*) FROM hub_log", [], |r| r.get(0)).unwrap()
}

/// A push whose handler panics half-way: 500 for it, and nothing of it
/// kept, on disk or in a pull; the next device's push and pull work, and
/// the first device's next try goes.
#[test]
fn a_push_that_panics_is_500_and_the_next_device_syncs() {
    let (h, addr, trip, path) = hub("push");
    let (a, token_a) = phone(&h, &addr, "iPad");
    let (b, token_b) = phone(&h, &addr, "iPhone");
    add_note(&a, "SYNC TEST from the iPad");
    add_note(&a, "SYNC TEST also from the iPad");
    trip.store(true, Ordering::SeqCst);
    let payloads: Vec<String> = log::pending(&a).unwrap().into_iter().map(|(c, _, _)| c.to_json()).collect();
    assert_eq!(payloads.len(), 2);
    assert_eq!(push_raw(&addr, &token_a, &payloads), 500);
    assert_eq!(on_disk(&path), 0, "half of the push was kept");

    add_note(&b, "SYNC TEST from the iPhone");
    sync_once(&b, &HttpTransport::new(&addr, &token_b)).unwrap();
    assert_eq!(titles(&b), ["SYNC TEST from the iPhone"], "the iPhone sees none of the iPad's half");
    assert_eq!(on_disk(&path), 1);

    sync_once(&a, &HttpTransport::new(&addr, &token_a)).unwrap();
    sync_once(&b, &HttpTransport::new(&addr, &token_b)).unwrap();
    assert_eq!(titles(&b), ["SYNC TEST also from the iPad", "SYNC TEST from the iPad", "SYNC TEST from the iPhone"]);
    assert_eq!(on_disk(&path), 3);
}

/// The database's lock poisoned by a handler that panicked in the middle
/// of a transaction of its own: taken again, the transaction rolled back
/// (here it had removed every paired device), and devices sync.
#[test]
fn a_poisoned_database_lock_is_taken_again_with_nothing_half_done() {
    let (h, addr, _trip, _path) = hub("db");
    let (a, token_a) = phone(&h, &addr, "iPad");
    let shared = h.shared.clone();
    let poisoned = std::thread::spawn(move || {
        let g = shared.db.lock().unwrap();
        g.execute_batch("BEGIN IMMEDIATE; DELETE FROM paired_devices;").unwrap();
        panic!("a handler that panics holding the database (test)");
    })
    .join();
    assert!(poisoned.is_err() && h.shared.db.is_poisoned());

    add_note(&a, "SYNC TEST after the panic");
    sync_once(&a, &HttpTransport::new(&addr, &token_a)).unwrap();
    let (b, token_b) = phone(&h, &addr, "iPhone");
    sync_once(&b, &HttpTransport::new(&addr, &token_b)).unwrap();
    assert_eq!(titles(&b), ["SYNC TEST after the panic"]);
    assert_eq!(h.devices().len(), 2, "the half-done removal was kept");
}

/// The hub's storage, refusing every write as its full disk does
/// (`HUB_DISK_FULL`, the words `learning_skills_hub`'s `sql()` gives
/// SQLite's SQLITE_FULL, tested in `crates/hub/tests/disk_full.rs`).
struct FullDisk(Box<dyn learning_skills_hub::Storage>);

impl learning_skills_hub::Storage for FullDisk {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        self.0.has(user, library, change_id)
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        self.0.rev(user, library, uid)
    }
    fn append(&mut self, _: &str, _: &str, _: &learning_skills_store::change::Change, _: Option<i64>) -> Result<(), String> {
        Err(learning_skills_sync::HUB_DISK_FULL.into())
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        self.0.read(user, library, after, limit, max_bytes)
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn learning_skills_hub::Storage) -> Result<learning_skills_sync::PushResult, String>) -> Result<learning_skills_sync::PushResult, String> {
        f(self)
    }
}

/// The hub's full disk on a push answers 507 `disk_full`, `Retry-After:
/// 300`, in the hub's own sentence (owner, 2026-12-22); the device reads
/// it as `HubDiskFull`, with nothing marked pushed.
#[test]
fn a_push_to_a_full_hub_is_507_disk_full_and_the_phone_keeps_it() {
    let path = scratch("full");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let storage = FullDisk(Box::new(SqliteStorage::open(&path).unwrap()));
    let h = HubServer::start_with(o, Some(Box::new(storage))).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    let (a, token) = phone(&h, &addr, "iPhone");
    add_note(&a, "SYNC TEST full disk");

    use std::io::{Read, Write};
    let payloads: Vec<String> = log::pending(&a).unwrap().into_iter().map(|(c, _, _)| c.to_json()).collect();
    let body = serde_json::json!({ "changes": payloads }).to_string();
    let mut c = std::net::TcpStream::connect(&addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let head = format!(
        "POST /v1/changes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n{PROTOCOL_HEADER}: {PROTOCOL}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    c.write_all(head.as_bytes()).unwrap();
    c.write_all(body.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    assert!(out.starts_with("HTTP/1.1 507"), "{out}");
    assert!(out.to_ascii_lowercase().contains("\r\nretry-after: 300\r\n"), "{out}");
    let json: Value = serde_json::from_str(out.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(json, serde_json::json!({ "error": "disk_full", "message": learning_skills_sync::HUB_DISK_FULL }));

    let err = sync_once(&a, &HttpTransport::new(&addr, &token)).unwrap_err();
    assert!(learning_skills_sync::is_disk_full(&err), "{err:?}");
    assert!(
        matches!(&err, learning_skills_sync::SyncError::Transport(learning_skills_sync::TransportError::HubDiskFull(Some(d))) if *d == Duration::from_secs(300)),
        "{err:?}"
    );
    assert!(log::pending(&a).unwrap().iter().all(|(_, _, pushed)| !pushed), "nothing marked pushed");
}

// ---- the Mac's card: which devices its full disk refused ----

/// `FullDisk` while `full` is set; the hub's own storage once it's not
/// (space freed).
struct FullWhile(Box<dyn learning_skills_hub::Storage>, Arc<AtomicBool>);

impl learning_skills_hub::Storage for FullWhile {
    fn has(&self, user: &str, library: &str, change_id: &str) -> Result<bool, String> {
        self.0.has(user, library, change_id)
    }
    fn rev(&self, user: &str, library: &str, uid: &str) -> Result<Option<i64>, String> {
        self.0.rev(user, library, uid)
    }
    fn append(&mut self, user: &str, library: &str, c: &learning_skills_store::change::Change, rev: Option<i64>) -> Result<(), String> {
        if self.1.load(Ordering::SeqCst) {
            return Err(learning_skills_sync::HUB_DISK_FULL.into());
        }
        self.0.append(user, library, c, rev)
    }
    fn read(&self, user: &str, library: &str, after: u64, limit: usize, max_bytes: usize) -> Result<(Vec<(u64, String)>, bool), String> {
        self.0.read(user, library, after, limit, max_bytes)
    }
    fn atomically(&mut self, f: &mut dyn FnMut(&mut dyn learning_skills_hub::Storage) -> Result<learning_skills_sync::PushResult, String>) -> Result<learning_skills_sync::PushResult, String> {
        f(self)
    }
}

fn full_hub(name: &str) -> (HubServer, String, Arc<AtomicBool>) {
    let path = scratch(name);
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let full = Arc::new(AtomicBool::new(true));
    let storage = FullWhile(Box::new(SqliteStorage::open(&path).unwrap()), full.clone());
    let h = HubServer::start_with(o, Some(Box::new(storage))).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (h, addr, full)
}

/// A device whose push the full disk refused is named for the Mac's card;
/// one that didn't sync isn't. Its next push, with space again, clears it.
#[test]
fn the_card_names_a_device_the_full_disk_refused_until_it_syncs_again() {
    let (h, addr, full) = full_hub("refused");
    let (a, token) = phone(&h, &addr, "SYNC TEST iPhone");
    let (_b, _) = phone(&h, &addr, "SYNC TEST iPad");
    assert!(h.disk_full_devices().is_empty(), "nothing refused yet");
    add_note(&a, "SYNC TEST full disk");
    assert!(sync_once(&a, &HttpTransport::new(&addr, &token)).is_err());
    assert_eq!(h.disk_full_devices(), ["SYNC TEST iPhone"]);
    full.store(false, Ordering::SeqCst);
    sync_once(&a, &HttpTransport::new(&addr, &token)).unwrap();
    assert!(h.disk_full_devices().is_empty(), "space again: gone with its next push");
}

/// A device that doesn't come back can't keep the line up: a refusal
/// counts for twice its Retry-After.
#[test]
fn a_refusal_counts_for_ten_minutes() {
    let (h, addr, _full) = full_hub("expires");
    let (a, token) = phone(&h, &addr, "SYNC TEST iPhone");
    add_note(&a, "SYNC TEST full disk");
    assert!(sync_once(&a, &HttpTransport::new(&addr, &token)).is_err());
    let now = Instant::now();
    assert_eq!(h.disk_full_devices_at(now + Duration::from_secs(599)), ["SYNC TEST iPhone"]);
    assert!(h.disk_full_devices_at(now + Duration::from_secs(601)).is_empty());
}

/// Two devices refused: both named, in order.
#[test]
fn two_refused_devices_are_both_named() {
    let (h, addr, _full) = full_hub("two");
    let (a, ta) = phone(&h, &addr, "SYNC TEST iPhone");
    let (b, tb) = phone(&h, &addr, "SYNC TEST Neovim");
    add_note(&a, "SYNC TEST a");
    add_note(&b, "SYNC TEST b");
    assert!(sync_once(&a, &HttpTransport::new(&addr, &ta)).is_err());
    assert!(sync_once(&b, &HttpTransport::new(&addr, &tb)).is_err());
    assert_eq!(h.disk_full_devices(), ["SYNC TEST Neovim", "SYNC TEST iPhone"]);
}
