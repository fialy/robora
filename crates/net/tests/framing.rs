//! Each request through the front, checked and framed (body-deadlines.md,
//! the hub, step 2b): what could make the front and the hub disagree about
//! where a request ends is refused with 400, and each body has its own
//! deadline (408). Everything a device of ours sends still gets through.

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_net::{BodyLimits, HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::sync_once;
use rusqlite::Connection;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};

fn hub(name: &str, bodies: BodyLimits) -> (HubServer, String) {
    let d = std::env::temp_dir().join(format!("lsa-framing-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("library.db");
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.bodies = bodies;
    o.refused_read = Duration::from_secs(2);
    let h = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (h, addr)
}

fn quick(base_secs: u64) -> BodyLimits {
    BodyLimits { base: Duration::from_secs(base_secs), ..BodyLimits::default() }
}

/// A paired phone: its database and token.
fn phone(h: &HubServer, addr: &str, name: &str) -> (Connection, String) {
    let p = pair(addr, &h.new_code(), name, name).unwrap();
    let conn = open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    (conn, p.token)
}

fn add_note(conn: &Connection, title: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown("words");
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn titles(conn: &Connection) -> Vec<String> {
    let lib = read_library(conn).unwrap();
    lib.roots().iter().map(|&id| lib.get(id).unwrap().title.text.clone()).collect()
}

/// The push a phone would send for its first pending change: the
/// request, whole.
fn push_request(conn: &Connection, token: &str) -> Vec<u8> {
    let payload: String = conn.query_row("SELECT payload FROM pending_changes ORDER BY rowid LIMIT 1", [], |r| r.get(0)).unwrap();
    let body = serde_json::json!({ "changes": [payload] }).to_string();
    let mut r = format!("POST /v1/changes HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    r.extend_from_slice(body.as_bytes());
    r
}

fn hello_request() -> &'static [u8] {
    b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\n\r\n"
}

/// Everything the connection answers until it closes (or 10 s).
fn answers(c: &mut TcpStream) -> String {
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    String::from_utf8_lossy(&got).to_string()
}

fn statuses(text: &str) -> Vec<&str> {
    text.match_indices("HTTP/1.1 ").map(|(i, _)| &text[i + 9..i + 12]).collect()
}

fn hello_works(addr: &str) -> bool {
    let mut c = TcpStream::connect(addr).unwrap();
    c.write_all(b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    statuses(&answers(&mut c)) == ["200"]
}

#[test]
fn each_refusal_is_a_400_and_the_next_connection_works() {
    let (h, addr) = hub("refusals", BodyLimits::default());
    let (_p, token) = phone(&h, &addr, "Phone");
    let start = format!("POST /v1/changes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n");
    let big = format!("X-Big: {}\r\n", "a".repeat(17 << 10));
    // An empty push the hub itself takes (200), sent whole and in chunks.
    let (body, chunks) = ("{\"changes\":[]}", "e\r\n{\"changes\":[]}\r\n0\r\n\r\n");
    let fine = format!("{start}Content-Length: 14\r\n\r\n{body}");
    let cases: Vec<(&str, String)> = vec![
        ("length and chunks", format!("{start}Content-Length: 14\r\nTransfer-Encoding: chunked\r\n\r\n{body}")),
        ("two lengths", format!("{start}Content-Length: 14\r\nContent-Length: 14\r\n\r\n{body}")),
        ("a length that isn't a plain number", format!("{start}Content-Length: +14\r\n\r\n{body}")),
        ("a coding other than chunked", format!("{start}Transfer-Encoding: gzip, chunked\r\n\r\n{chunks}")),
        ("a head over 16 KiB", format!("{start}{big}Content-Length: 14\r\n\r\n{body}")),
        ("a bad chunk-size line", format!("{start}Transfer-Encoding: chunked\r\n\r\nex\r\n{body}\r\n0\r\n\r\n")),
        ("a folded line", format!("{start}Content-Type: application/json\r\n Content-Length: 14\r\n\r\n{body}")),
        ("a space before the colon", format!("{start}Content-Length : 14\r\n\r\n{body}")),
        ("a tab before the colon", format!("{start}Transfer-Encoding\t: chunked\r\n\r\n{chunks}")),
        ("a control byte in a name", format!("{start}X-A\x01b: 1\r\nContent-Length: 14\r\n\r\n{body}")),
    ];
    let mut c = TcpStream::connect(&addr).unwrap();
    c.write_all(fine.replace("HTTP/1.1\r\n", "HTTP/1.1\r\nConnection: close\r\n").as_bytes()).unwrap();
    assert_eq!(statuses(&answers(&mut c)), ["200"], "the push itself is fine");
    // Behind a trailer, the hub (which reads none) would find a request
    // the front never framed: three answers for two requests.
    let smuggle = format!("{start}Transfer-Encoding: chunked\r\n\r\n{}0\r\nXGET: /v1/hello HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\n\r\nGET /v1/hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", &chunks[..chunks.len() - 5]);
    let short_cr = format!("{start}Transfer-Encoding: chunked\r\n\r\ne;\rb\r\n{body}\r\n0\r\n\r\n");
    let cases = cases.into_iter().chain([("a trailer field", smuggle), ("a CR in a chunk-size line", short_cr)]);
    for (what, req) in cases {
        let mut c = TcpStream::connect(&addr).unwrap();
        c.write_all(req.as_bytes()).unwrap();
        let text = answers(&mut c);
        assert_eq!(statuses(&text), ["400"], "{what}: {text:?}");
        assert!(text.contains("\"error\":\"bad_request\"") && text.contains("Connection: close"), "{what}: {text}");
        assert!(!text.contains("tiny-http"), "{what}: the front's own answer, the hub never saw it: {text}");
        assert!(hello_works(&addr), "{what}: a fresh connection works");
    }
}

/// A push and a hello, each split at every byte boundary (two writes, a
/// moment apart): each gets its answer, on the same connection (200, or
/// the hub's own 429 once it's asked too often: either way it read the
/// request whole).
#[test]
fn a_request_split_at_any_byte_still_gets_through() {
    let (h, addr) = hub("split", BodyLimits::default());
    let (p, token) = phone(&h, &addr, "Phone");
    add_note(&p, "Split");
    let push = push_request(&p, &token);
    for req in [hello_request(), &push[..]] {
        let mut c = TcpStream::connect(&addr).unwrap();
        c.set_nodelay(true).unwrap();
        for cut in 0..=req.len() {
            c.write_all(&req[..cut]).unwrap();
            std::thread::sleep(Duration::from_micros(300));
            c.write_all(&req[cut..]).unwrap();
            // One answer each, on the same connection.
            let mut got = Vec::new();
            let mut b = [0u8; 4096];
            c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            while !answer_complete(&got) {
                let n = c.read(&mut b).expect("an answer");
                assert!(n > 0, "closed at cut {cut}");
                got.extend_from_slice(&b[..n]);
            }
            assert!(got.starts_with(b"HTTP/1.1 200") || got.starts_with(b"HTTP/1.1 429"), "cut {cut}: {:?}", String::from_utf8_lossy(&got));
        }
    }
}

/// An answer's head and its whole body (by Content-Length) are in `got`.
fn answer_complete(got: &[u8]) -> bool {
    let text = String::from_utf8_lossy(got);
    let Some(end) = text.find("\r\n\r\n") else { return false };
    let len: usize = text[..end].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
    got.len() >= end + 4 + len
}

/// Kept alive: a push and a hello in one write both get through, in
/// order, on one connection.
#[test]
fn two_requests_in_one_write() {
    let (h, addr) = hub("two", BodyLimits::default());
    let (p, token) = phone(&h, &addr, "Phone");
    add_note(&p, "Two at once");
    let mut both = push_request(&p, &token);
    both.extend_from_slice(b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    let mut c = TcpStream::connect(&addr).unwrap();
    c.write_all(&both).unwrap();
    let text = answers(&mut c);
    assert_eq!(statuses(&text), ["200", "200"], "{text}");
    let (other, k) = phone(&h, &addr, "Other");
    sync_once(&other, &HttpTransport::new(&addr, &k)).unwrap();
    assert!(titles(&other).contains(&"Two at once".to_string()));
}

/// A push whose body stops short is cut off at its deadline (here 1 s):
/// 408, nothing of it stored, and another device syncs meanwhile. Sent
/// again in full, it goes in.
#[test]
fn a_push_cut_off_changes_nothing() {
    let (h, addr) = hub("cut", quick(1));
    let (p, token) = phone(&h, &addr, "Phone");
    let (other, k) = phone(&h, &addr, "Other");
    add_note(&p, "Cut off");
    let push = push_request(&p, &token);
    let mut c = TcpStream::connect(&addr).unwrap();
    let sent = Instant::now();
    c.write_all(&push[..push.len() - 1]).unwrap();
    // Meanwhile, another device syncs.
    sync_once(&other, &HttpTransport::new(&addr, &k)).unwrap();
    let text = answers(&mut c);
    assert_eq!(statuses(&text), ["408"], "{text}");
    assert!(text.contains("\"error\":\"too_slow\""), "{text}");
    assert!(sent.elapsed() < Duration::from_secs(5), "{:?}", sent.elapsed());
    sync_once(&other, &HttpTransport::new(&addr, &k)).unwrap();
    assert!(!titles(&other).contains(&"Cut off".to_string()), "nothing of it stored");
    sync_once(&p, &HttpTransport::new(&addr, &token)).unwrap();
    sync_once(&other, &HttpTransport::new(&addr, &k)).unwrap();
    assert!(titles(&other).contains(&"Cut off".to_string()));
}

/// A slow body that keeps to its deadline (3 s, sent over about 1.5 s)
/// is read whole.
#[test]
fn a_slow_body_in_time_is_read() {
    let (h, addr) = hub("slow", quick(3));
    let (p, token) = phone(&h, &addr, "Phone");
    add_note(&p, "Slow but sure");
    let push = push_request(&p, &token);
    let mut c = TcpStream::connect(&addr).unwrap();
    c.set_nodelay(true).unwrap();
    for part in push.chunks(push.len().div_ceil(4)) {
        c.write_all(part).unwrap();
        std::thread::sleep(Duration::from_millis(400));
    }
    c.shutdown(std::net::Shutdown::Write).ok();
    let text = answers(&mut c);
    assert_eq!(statuses(&text), ["200"], "{text}");
    let (other, k) = phone(&h, &addr, "Other");
    sync_once(&other, &HttpTransport::new(&addr, &k)).unwrap();
    assert!(titles(&other).contains(&"Slow but sure".to_string()));
}

/// Step 3: a head has `head_timeout` (here 1 s) from its first byte, or
/// for a connection's first request from the connection itself; between
/// requests the idle time (120 s) holds.
fn hub_heads(name: &str) -> (HubServer, String) {
    let d = std::env::temp_dir().join(format!("lsa-heads-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("library.db");
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.head_timeout = Duration::from_secs(1);
    let h = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (h, addr)
}

/// How long until the front closes `c` (reading what it says), at most 10 s.
fn closed_after(c: &mut TcpStream, since: Instant) -> (Duration, String) {
    let text = answers(c);
    (since.elapsed(), text)
}

#[test]
fn a_connection_that_sends_nothing_is_closed_at_the_head_time() {
    let (_h, addr) = hub_heads("silent");
    let since = Instant::now();
    let mut c = TcpStream::connect(&addr).unwrap();
    let (took, text) = closed_after(&mut c, since);
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert_eq!(text, "", "nothing came, nothing said");
    assert!(hello_works(&addr));
}

#[test]
fn half_a_head_then_silence_gets_408() {
    let (_h, addr) = hub_heads("half");
    let since = Instant::now();
    let mut c = TcpStream::connect(&addr).unwrap();
    c.write_all(b"GET /v1/hello HTTP/1.1\r\nHo").unwrap();
    let (took, text) = closed_after(&mut c, since);
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert_eq!(statuses(&text), ["408"], "{text}");
}

/// A head sent a byte every 200 ms keeps the connection busy, but not
/// past its time.
#[test]
fn a_head_trickled_in_gets_408_at_its_time() {
    let (_h, addr) = hub_heads("trickle");
    let mut c = TcpStream::connect(&addr).unwrap();
    c.set_nodelay(true).unwrap();
    let since = Instant::now();
    let head = b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Pad: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n\r\n";
    for b in head.iter() {
        if c.write_all(&[*b]).is_err() || since.elapsed() > Duration::from_secs(6) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let (took, text) = closed_after(&mut c, since);
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert_eq!(statuses(&text), ["408"], "{text}");
}

/// Between requests the head's clock doesn't run: a kept-alive
/// connection quiet for longer than it still works. The next head then
/// has its time from its own first byte.
#[test]
fn between_requests_the_idle_time_holds_and_the_next_head_has_its_own_time() {
    let (_h, addr) = hub_heads("between");
    let mut c = TcpStream::connect(&addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    for _ in 0..2 {
        c.write_all(hello_request()).unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 4096];
        while !answer_complete(&got) {
            let n = c.read(&mut b).unwrap();
            assert!(n > 0, "closed");
            got.extend_from_slice(&b[..n]);
        }
        assert!(got.starts_with(b"HTTP/1.1 200"), "{:?}", String::from_utf8_lossy(&got));
        std::thread::sleep(Duration::from_millis(1800));
    }
    let since = Instant::now();
    c.write_all(b"GET /v1/hello HTTP/1.1\r\n").unwrap();
    let (took, text) = closed_after(&mut c, since);
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert_eq!(statuses(&text), ["408"], "{text}");
}

/// One request on its own connection: the status and the whole answer.
fn ask(addr: &str, req: &str) -> (String, String) {
    let mut c = TcpStream::connect(addr).unwrap();
    c.write_all(req.replace("HTTP/1.1\r\n", "HTTP/1.1\r\nConnection: close\r\n").as_bytes()).unwrap();
    let text = answers(&mut c);
    (statuses(&text).first().map_or(String::new(), |s| s.to_string()), text)
}

/// The hub learns a device's address only from the front: a request
/// naming its own is refused by the front (400), whatever the case.
#[test]
fn a_devices_own_peer_line_is_refused_by_the_front() {
    let (_h, addr) = hub("peer-line", BodyLimits::default());
    for line in ["x-lsk-peer: 10.0.0.9", "X-LSK-PEER: 10.0.0.9", "X-Lsk-Peer: 127.0.0.1"] {
        let (status, text) = ask(&addr, &format!("GET /v1/hello HTTP/1.1\r\nHost: x\r\n{line}\r\n\r\n"));
        assert_eq!(status, "400", "{line}: {text}");
        assert!(!text.contains("tiny-http"), "{line}: the front's own answer: {text}");
    }
    assert!(hello_works(&addr));
}

/// Requests without a good token, per address and minute: hello 60,
/// a wrong pairing code 30, a wrong token 100; then 429 with Retry-After.
/// A paired device with its good token isn't held up by any of it.
#[test]
fn requests_without_a_good_token_are_limited_per_address() {
    let (h, addr) = hub("open-limits", BodyLimits::default());
    let (p, token) = phone(&h, &addr, "Phone");
    let hello = "GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\n\r\n";
    let bad = "GET /v1/changes?since=0 HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\nAuthorization: Bearer wrong\r\n\r\n";
    let body = r#"{"code":"000000","device_id":"d","device_name":"D"}"#;
    let pair = format!("POST /v1/pair HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    // `phone` paired once already: one of the 30.
    for (what, req, limit, before) in [("hello", hello, 60, "200"), ("a wrong token", bad, 100, "401"), ("a wrong code", pair.as_str(), 29, "401")] {
        for i in 0..limit {
            assert_eq!(ask(&addr, req).0, before, "{what} {i}");
        }
        let (status, text) = ask(&addr, req);
        assert_eq!(status, "429", "{what}: {text}");
        assert!(text.contains("\"error\":\"slow_down\"") && text.contains("Retry-After: "), "{what}: {text}");
    }
    add_note(&p, "Still syncs");
    sync_once(&p, &HttpTransport::new(&addr, &token)).expect("a good token isn't counted");
}

/// A phone's normal use at its fastest, squeezed into well under one
/// minute (every limit sees it all at once, so this is harder than the
/// real minute): pairing, then 30 rounds (one per 2 s, a minute's worth,
/// for an edit every 2 s), each with a hello (more than the app sends: its
/// rounds send none) and a pull and push, plus 10 more hellos (the app
/// looking for the Mac again). Not one 429.
#[test]
fn a_normal_minute_at_the_fastest_rate_never_meets_a_429() {
    let (h, addr) = hub("normal-minute", BodyLimits::default());
    let (p, token) = phone(&h, &addr, "Phone");
    let t = HttpTransport::new(&addr, &token);
    let hello = "GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\n\r\n";
    let started = Instant::now();
    for round in 0..30 {
        assert_eq!(ask(&addr, hello).0, "200", "round {round}: hello");
        add_note(&p, &format!("Edit {round}"));
        let r = sync_once(&p, &t).unwrap_or_else(|e| panic!("round {round}: {e:?}"));
        assert_eq!(r.pushed, 1, "round {round}");
        // Well under the per-device 30 a second.
        std::thread::sleep(Duration::from_millis(150));
    }
    for i in 0..10 {
        assert_eq!(ask(&addr, hello).0, "200", "hello {i}");
    }
    assert!(started.elapsed() < Duration::from_secs(55), "all in one minute's window");
}
