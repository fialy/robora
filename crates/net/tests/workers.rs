//! The hub serves several requests at once (body-deadlines.md, step 1):
//! one slow device, sending or reading, never stops the others; pairing
//! stays one code, one device, five wrong tries, however many come at
//! once.


use learning_skills_core::format::markdown::from_markdown;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{TransportError, sync_once};
use rusqlite::Connection;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-workers-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db")
}

fn hub(name: &str) -> (Connection, HubServer, String) {
    let path = scratch(name);
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path, "Test Mac", "hub-1", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let h = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (conn, h, addr)
}

fn phone(h: &HubServer, addr: &str, name: &str) -> (Connection, String) {
    let p = pair(addr, &h.new_code(), name, name).unwrap();
    let conn = open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    (conn, p.token)
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

/// `GET /v1/hello`: its status line and how long it took (at most 8 s).
fn hello(addr: &str) -> (String, Duration) {
    let start = Instant::now();
    let mut c = TcpStream::connect(addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    c.write_all(b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut buf = vec![0u8; 64];
    let n = c.read(&mut buf).unwrap_or(0);
    (String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string(), start.elapsed())
}

/// A device with no token starts a 100 KB pairing request and stops
/// sending: the hub still answers others at once, and another device
/// syncs.
#[test]
fn a_body_that_stops_coming_holds_up_nobody_else() {
    let (_mac, h, addr) = hub("slow-body");
    let (b, token) = phone(&h, &addr, "iPhone");
    let mut slow = TcpStream::connect(&addr).unwrap();
    slow.write_all(b"POST /v1/pair HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: 100000\r\n\r\n{\"code\":").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let (line, took) = hello(&addr);
    assert!(line.contains(" 200 "), "{line:?} after {took:?}");
    assert!(took < Duration::from_secs(2), "{took:?}");
    add_note(&b, "SYNC TEST meanwhile", "pushed while another waits");
    let start = Instant::now();
    sync_once(&b, &HttpTransport::new(&addr, &token)).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    drop(slow);
}

/// A device that asks for a big pull and doesn't read the answer: the
/// worker writing it waits, holding no lock; another device syncs.
#[test]
fn an_answer_nobody_reads_holds_up_nobody_else() {
    let (_mac, h, addr) = hub("slow-answer");
    let (a, token_a) = phone(&h, &addr, "iPad");
    let (b, token_b) = phone(&h, &addr, "iPhone");
    let text = "x".repeat(20_000);
    let mut lib = read_library(&a).unwrap();
    for i in 0..200 {
        let id = lib.add_for_tests(format!("SYNC TEST {i}"), None);
        lib.get_mut(id).unwrap().blocks = from_markdown(&text);
        lib.mark_dirty(id);
    }
    save_changes_in(&a, &mut lib, 2).unwrap();
    sync_once(&a, &HttpTransport::new(&addr, &token_a)).unwrap();
    // About 4 MB of answer, more than the sockets hold; never read.
    let mut stuck = TcpStream::connect(&addr).unwrap();
    stuck
        .write_all(format!("GET /v1/changes?limit=200 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token_a}\r\nX-Protocol: 1\r\n\r\n").as_bytes())
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    add_note(&b, "SYNC TEST meanwhile", "pushed while another doesn't read");
    let start = Instant::now();
    let (line, _) = hello(&addr);
    assert!(line.contains(" 200 "), "{line:?}");
    sync_once(&b, &HttpTransport::new(&addr, &token_b)).unwrap();
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    drop(stuck);
}

/// The same right code, sent by several devices at the same moment,
/// pairs exactly one of them.
#[test]
fn one_code_sent_at_once_pairs_one_device() {
    let mut at = None;
    for round in 0..20 {
        // A fresh hub every 3 rounds: 24 tries, under the 30 a minute one
        // address may send (this is about the race, not the limit).
        if round % 3 == 0 {
            at = Some(hub(&format!("one-code-{round}")));
        }
        let (_, h, addr) = at.as_ref().unwrap();
        let code = h.new_code();
        let go = Arc::new(Barrier::new(8));
        let tries: Vec<_> = (0..8)
            .map(|i| {
                let (addr, code, go) = (addr.clone(), code.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    pair(&addr, &code, &format!("d{round}-{i}"), "Phone").is_ok()
                })
            })
            .collect();
        let paired = tries.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count();
        assert_eq!(paired, 1, "round {round}");
    }
}

/// Wrong codes sent at once each use up one try, no more and no fewer:
/// four leave the right one working, five use the code up.
#[test]
fn wrong_codes_sent_at_once_each_use_one_try() {
    let (_mac, h, addr) = hub("wrong-codes");
    for (wrong, still_good) in [(4, true), (5, false)] {
        let code = h.new_code();
        let bad = if code == "000000" { "111111".to_string() } else { "000000".to_string() };
        let go = Arc::new(Barrier::new(wrong));
        let tries: Vec<_> = (0..wrong)
            .map(|i| {
                let (addr, bad, go) = (addr.clone(), bad.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    pair(&addr, &bad, &format!("w{wrong}-{i}"), "Phone")
                })
            })
            .collect();
        for t in tries {
            assert_eq!(t.join().unwrap(), Err(TransportError::Unauthorized));
        }
        assert_eq!(pair(&addr, &code, &format!("right-{wrong}"), "Phone").is_ok(), still_good, "{wrong} wrong");
    }
}
