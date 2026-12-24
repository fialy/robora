//! TLS under trouble, as a phone's engine meets it (case 1): the upgrade
//! cut during `/v1/pin`, its rotation's answer lost, and the Mac
//! restarted between the rotation and the new token's first use. The
//! phone ends up syncing over TLS with one token every time, and a token
//! it never got never works.
//!
//! Two proxies stand between the phone and the Mac, at addresses that
//! stay put while the Mac restarts on new ports: one for HTTP, which
//! points the hello's TLS port at the other, a TCP proxy that can cut one
//! chosen TLS connection.

use learning_skills_engine::{Engine, EngineError};
use learning_skills_net::{HubServer, Options, TlsOptions};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LIB: &str = "lib-tls-trouble";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lsa-tls-trouble-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The Mac's hub over `dir`'s library and key, on this machine only.
fn mac(dir: &Path) -> HubServer {
    let db = dir.join("library.db");
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some(LIB)).unwrap();
    }
    let mut o = Options::new(db, "Test Mac", "hub-tls-trouble", LIB);
    // A listener on every interface would ask macOS's firewall.
    o.bind = std::net::IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    HubServer::start(o).unwrap()
}

/// What happens to the next TLS connections, in order; any after them
/// pass.
#[derive(Clone, Copy, Debug)]
enum Cut {
    Pass,
    /// Closed once the phone's first bytes (its hello) arrive.
    Handshake,
    /// Everything the phone sends goes up, but nothing comes back once
    /// its request has gone: the Mac does the work, the phone never hears.
    Answer,
}

struct Proxies {
    http: u16,
    to: Arc<Mutex<(u16, u16)>>,
    cuts: Arc<Mutex<VecDeque<Cut>>>,
    /// The phone's encrypted records past its TLS hello big enough to
    /// carry a request, on every TLS connection. A refused key's alert
    /// is encrypted too (19 bytes), but a request with its token is far
    /// bigger: none means no request, and no token, ever left it.
    records: Arc<AtomicUsize>,
    /// Hellos asked.
    hellos: Arc<AtomicUsize>,
}

impl Proxies {
    fn new(server: &HubServer) -> Proxies {
        Proxies::on(server, 0)
    }

    /// With the HTTP side on `http_port` (0: any).
    fn on(server: &HubServer, http_port: u16) -> Proxies {
        let (records, hellos): (Arc<AtomicUsize>, Arc<AtomicUsize>) = (Arc::default(), Arc::default());
        let to = Arc::new(Mutex::new((server.port, server.tls_port.unwrap())));
        let cuts: Arc<Mutex<VecDeque<Cut>>> = Arc::default();
        let tls_l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let tls = tls_l.local_addr().unwrap().port();
        let (t, c, r) = (to.clone(), cuts.clone(), records.clone());
        std::thread::spawn(move || {
            for phone in tls_l.incoming().flatten() {
                let cut = c.lock().unwrap().pop_front().unwrap_or(Cut::Pass);
                let port = t.lock().unwrap().1;
                let r = r.clone();
                std::thread::spawn(move || tcp_relay(phone, port, cut, r));
            }
        });
        let http_l = TcpListener::bind((Ipv4Addr::LOCALHOST, http_port)).unwrap();
        let http = http_l.local_addr().unwrap().port();
        let (t, h) = (to.clone(), hellos.clone());
        std::thread::spawn(move || {
            for phone in http_l.incoming().flatten() {
                let (t, h) = (t.clone(), h.clone());
                std::thread::spawn(move || http_relay(phone, t, tls, h));
            }
        });
        Proxies { http, to, cuts, records, hellos }
    }

    fn cut(&self, cuts: &[Cut]) {
        self.cuts.lock().unwrap().extend(cuts);
    }

    /// The Mac came back on other ports: the phone's addresses stay.
    fn point_at(&self, server: &HubServer) {
        *self.to.lock().unwrap() = (server.port, server.tls_port.unwrap());
    }
}

/// One TLS connection, copied both ways at the TCP level, or cut.
fn tcp_relay(mut phone: TcpStream, port: u16, cut: Cut, records: Arc<AtomicUsize>) {
    let Ok(mut mac) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)) else { return };
    let mut first = [0u8; 4096];
    let n = phone.read(&mut first).unwrap_or(0);
    if n == 0 || matches!(cut, Cut::Handshake) {
        let _ = phone.shutdown(Shutdown::Both);
        return;
    }
    if mac.write_all(&first[..n]).is_err() {
        return;
    }
    // The phone's records after its hello: its Finished, then its
    // request (application data, type 23). Once the second has gone, the
    // request is on its way.
    let sent = Arc::new(Mutex::new(0usize));
    let (mut up_from, mut up_to) = (phone.try_clone().unwrap(), mac.try_clone().unwrap());
    let s = sent.clone();
    let up = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut b = [0u8; 16384];
        loop {
            let n = match up_from.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if up_to.write_all(&b[..n]).is_err() {
                break;
            }
            buf.extend_from_slice(&b[..n]);
            while buf.len() >= 5 {
                let len = 5 + u16::from_be_bytes([buf[3], buf[4]]) as usize;
                if buf.len() < len {
                    break;
                }
                if buf[0] == 23 && len - 5 > 64 {
                    records.fetch_add(1, Ordering::SeqCst);
                }
                if buf[0] == 23 {
                    *s.lock().unwrap() += 1;
                }
                buf.drain(..len);
            }
        }
        let _ = up_to.shutdown(Shutdown::Write);
    });
    let mut b = [0u8; 16384];
    let _ = mac.set_read_timeout(Some(Duration::from_millis(100)));
    let mut quiet_since: Option<std::time::Instant> = None;
    loop {
        let lost = matches!(cut, Cut::Answer) && *sent.lock().unwrap() >= 2;
        match mac.read(&mut b) {
            Ok(0) => break,
            Ok(n) if !lost => {
                if phone.write_all(&b[..n]).is_err() {
                    break;
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        if lost {
            // The answer is thrown away; give the Mac a moment to have
            // done the work, then the phone's side goes dead.
            let since = *quiet_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() > Duration::from_millis(500) {
                break;
            }
        }
    }
    let _ = phone.shutdown(Shutdown::Both);
    let _ = mac.shutdown(Shutdown::Both);
    let _ = up.join();
}

/// One HTTP message (head, and a body by its length).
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
    assert!(!head.contains("transfer-encoding: chunked"), "the proxy reads bodies by their length");
    let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
    while buf.len() < head_end + len {
        let n = s.read(&mut b).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&b[..n]);
    }
    Some(buf)
}

/// HTTP to the Mac, each request on its own connection; the hello's TLS
/// port says the TLS proxy's.
fn http_relay(mut phone: TcpStream, to: Arc<Mutex<(u16, u16)>>, tls: u16, hellos: Arc<AtomicUsize>) {
    while let Some(req) = read_message(&mut phone) {
        let hello = req.starts_with(b"GET /v1/hello");
        if hello {
            hellos.fetch_add(1, Ordering::SeqCst);
        }
        let Ok(mut mac) = TcpStream::connect((Ipv4Addr::LOCALHOST, to.lock().unwrap().0)) else { return };
        if mac.write_all(&req).is_err() {
            return;
        }
        let Some(mut answer) = read_message(&mut mac) else { return };
        if hello {
            let end = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let mut v: serde_json::Value = serde_json::from_slice(&answer[end..]).unwrap();
            if v.get("tls").is_some() {
                v["tls"]["port"] = tls.into();
            }
            let body = serde_json::to_vec(&v).unwrap();
            let head: String = String::from_utf8_lossy(&answer[..end])
                .lines()
                .filter(|l| !l.is_empty() && !l.to_ascii_lowercase().starts_with("content-length:"))
                .map(|l| format!("{l}\r\n"))
                .collect();
            answer = format!("{head}Content-Length: {}\r\n\r\n", body.len()).into_bytes();
            answer.extend_from_slice(&body);
        }
        if phone.write_all(&answer).is_err() {
            return;
        }
    }
}

/// A phone, paired with the Mac over HTTP through the proxies: its token.
fn phone(dir: &Path, server: &HubServer, px: &Proxies) -> (Engine, String) {
    let phone = Engine::open(dir.join("phone.db").to_string_lossy().into_owned(), "Phone".into()).unwrap();
    let token = phone.pair("127.0.0.1".into(), px.http, server.new_code()).unwrap().token;
    (phone, token)
}

fn sync(phone: &Engine, px: &Proxies, token: &str) -> Result<(), EngineError> {
    phone.sync_once("127.0.0.1".into(), px.http, token.to_string(), true, 800).map(|_| ())
}

/// Whether the Mac has a rotation waiting for the phone's new token.
fn rotation_waiting(dir: &Path) -> bool {
    let conn = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    conn.query_row("SELECT COUNT(*) FROM paired_devices WHERE next_token_hash IS NOT NULL", [], |r| r.get::<_, i64>(0)).unwrap() > 0
}

/// After an upgrade that worked: only `token` syncs, over TLS; the
/// others don't, over either.
fn only_this_token_works(phone: &Engine, px: &Proxies, token: &str, others: &[&str]) {
    assert!(phone.hub_pinned().unwrap());
    sync(phone, px, token).unwrap();
    for t in others {
        assert!(matches!(sync(phone, px, t), Err(EngineError::Unauthorized)), "an old or lost token still works");
    }
}

#[test]
fn an_upgrade_cut_during_its_pin_leaves_the_phone_as_it_was_and_the_next_try_works() {
    for cut in [Cut::Handshake, Cut::Answer] {
        let dir = scratch(&format!("pin-{cut:?}"));
        let server = mac(&dir);
        let px = Proxies::new(&server);
        let (phone, old) = phone(&dir, &server, &px);
        px.cut(&[cut]);
        assert!(phone.upgrade_to_tls("127.0.0.1".into(), px.http, old.clone()).is_err(), "{cut:?}: the pin never came");
        assert!(!phone.hub_pinned().unwrap(), "{cut:?}: nothing pinned");
        assert!(!rotation_waiting(&dir), "{cut:?}: nothing started on the Mac");
        sync(&phone, &px, &old).expect("still syncing as before, over HTTP");
        let new = phone.upgrade_to_tls("127.0.0.1".into(), px.http, old.clone()).unwrap().expect("the next try upgrades");
        only_this_token_works(&phone, &px, &new, &[&old]);
        server.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_rotation_whose_answer_was_lost_is_asked_again_and_the_lost_token_never_works() {
    let dir = scratch("rotate-lost");
    let server = mac(&dir);
    let px = Proxies::new(&server);
    let (phone, old) = phone(&dir, &server, &px);
    // The pin's connection goes through; the rotation's answer is lost.
    px.cut(&[Cut::Pass, Cut::Answer]);
    assert!(phone.upgrade_to_tls("127.0.0.1".into(), px.http, old.clone()).is_err());
    assert!(rotation_waiting(&dir), "the Mac made a new token the phone never heard");
    // The old token is TLS-only now, and the phone isn't pinned yet: a
    // sync before the next try is refused, and says so.
    assert!(!phone.hub_pinned().unwrap());
    assert!(matches!(sync(&phone, &px, &old), Err(EngineError::Unauthorized)));
    // The next try (before syncing, as the app does) gets another.
    let new = phone.upgrade_to_tls("127.0.0.1".into(), px.http, old.clone()).unwrap().expect("upgraded on the next try");
    only_this_token_works(&phone, &px, &new, &[&old]);
    assert!(px.records.load(Ordering::SeqCst) > 0, "requests over TLS are counted");
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mac_restarted_between_the_rotation_and_its_first_use_takes_the_new_token() {
    let dir = scratch("restart");
    let server = mac(&dir);
    let px = Proxies::new(&server);
    let (phone, old) = phone(&dir, &server, &px);
    let new = phone.upgrade_to_tls("127.0.0.1".into(), px.http, old.clone()).unwrap().unwrap();
    server.stop();
    // The same key, other ports behind the same addresses.
    let server = mac(&dir);
    px.point_at(&server);
    assert!(rotation_waiting(&dir), "kept across the restart");
    only_this_token_works(&phone, &px, &new, &[&old]);
    assert!(!rotation_waiting(&dir), "ended at the first use");
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

// Case 7: the Mac restarted and its TLS port moved (the old one was
// taken). The phone finds the new one through the hello, which is
// advertised, not trusted: the pin still decides who it talks to.

/// The Mac's hub over `dir`, on HTTP port `port` (0: any) and any TLS port.
fn mac_on(dir: &Path, port: u16) -> HubServer {
    let db = dir.join("library.db");
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some(LIB)).unwrap();
    }
    let mut o = Options::new(db, "Test Mac", "hub-tls-trouble", LIB);
    o.bind = std::net::IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.port = port;
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    HubServer::start(o).unwrap()
}

#[test]
fn a_mac_back_on_a_new_tls_port_is_found_and_still_has_to_prove_its_key() {
    let dir = scratch("tls-port-moved");
    let server = mac_on(&dir, 0);
    let (http, old_tls) = (server.port, server.tls_port.unwrap());
    let phone = Engine::open(dir.join("phone.db").to_string_lossy().into_owned(), "Phone".into()).unwrap();
    let old = phone.pair("127.0.0.1".into(), http, server.new_code()).unwrap().token;
    let token = phone.upgrade_to_tls("127.0.0.1".into(), http, old).unwrap().unwrap();
    phone.sync_once("127.0.0.1".into(), http, token.clone(), true, 800).unwrap();
    server.stop();

    // Something else holds the old TLS port now; the Mac comes back on
    // the same HTTP port and another TLS port.
    let squatter = TcpListener::bind((Ipv4Addr::LOCALHOST, old_tls)).unwrap();
    let server = mac_on(&dir, http);
    assert_ne!(server.tls_port.unwrap(), old_tls);
    let made = phone.create_note(None, "SYNC TEST after the port moved".into()).unwrap();
    phone.sync_once("127.0.0.1".into(), http, token.clone(), true, 800).expect("found on its new TLS port");
    let hub = learning_skills_hub::lock(&server.hub()).pull(None, 1000).unwrap();
    assert!(hub.changes.iter().any(|c| format!("{c:?}").contains(&made)), "the note went over TLS");
    server.stop();
    drop(squatter);

    // Another key answers on the Mac's HTTP port, its TLS somewhere new:
    // the pinned handshake fails before any request, so it never sees
    // the token, and the port isn't kept.
    let other = scratch("tls-port-moved-other");
    let imitator = mac_on(&other, 0);
    let front = Proxies::on(&imitator, http);
    for n in 1..=3 {
        assert!(matches!(phone.sync_once("127.0.0.1".into(), http, token.clone(), true, 800), Err(EngineError::MacKeyChanged)));
        assert_eq!(front.records.load(Ordering::SeqCst), 0, "not one encrypted byte past the handshake: no request, no Authorization");
        assert_eq!(front.hellos.load(Ordering::SeqCst), n, "one hello and one more round per sync, never a loop");
    }
    let log = learning_skills_hub::lock(&imitator.hub()).pull(None, 1000).unwrap();
    assert!(log.changes.is_empty(), "nothing reached the other key's hub");
    imitator.stop();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

// Case 5: several phones at once, all over TLS, each making notes and
// syncing until every phone has every note; a watchdog fails the test
// instead of letting it hang.

/// `n` phones, each upgraded to TLS, each making `each` notes, syncing
/// at once until all have all: how long it took.
fn phones_at_once(name: &str, n: usize, each: usize, limit: Duration) -> Duration {
    let dir = scratch(name);
    let server = mac_on(&dir, 0);
    let http = server.port;
    let phones: Vec<(Engine, String)> = (0..n)
        .map(|i| {
            let p = Engine::open(dir.join(format!("phone-{i}.db")).to_string_lossy().into_owned(), format!("Phone {i}")).unwrap();
            let old = p.pair("127.0.0.1".into(), http, server.new_code()).unwrap().token;
            let token = p.upgrade_to_tls("127.0.0.1".into(), http, old).unwrap().unwrap();
            (p, token)
        })
        .collect();
    let want: std::collections::BTreeSet<String> = (0..n).flat_map(|i| (0..each).map(move |j| format!("SYNC TEST phone {i} note {j}"))).collect();
    let (done, finished) = std::sync::mpsc::channel();
    let start = std::time::Instant::now();
    for (i, (phone, token)) in phones.into_iter().enumerate() {
        let (done, want) = (done.clone(), want.clone());
        std::thread::spawn(move || {
            let mine: Vec<String> = (0..each).map(|j| phone.create_note(None, format!("SYNC TEST phone {i} note {j}")).unwrap()).collect();
            phone.set_markdown(mine[0].clone(), format!("Written on phone {i}.")).unwrap();
            for round in 0..60 {
                if let Err(e) = phone.sync_once("127.0.0.1".into(), http, token.clone(), true, 800) {
                    let _ = done.send(Err(format!("phone {i}, round {round}: {e:?}")));
                    return;
                }
                let have: std::collections::BTreeSet<String> = phone.tree().unwrap().into_iter().map(|r| r.title).collect();
                if want.is_subset(&have) {
                    let _ = done.send(Ok(i));
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = done.send(Err(format!("phone {i}: not everything after 60 rounds")));
        });
    }
    drop(done);
    for _ in 0..n {
        let left = limit.saturating_sub(start.elapsed());
        match finished.recv_timeout(left) {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => panic!("{e}"),
            Err(_) => panic!("watchdog: {n} phones not done after {limit:?}"),
        }
    }
    let took = start.elapsed();
    let log = learning_skills_hub::lock(&server.hub()).pull(None, 100_000).unwrap();
    assert!(log.changes.len() >= n * each, "{} changes on the Mac", log.changes.len());
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
    took
}

#[test]
fn three_phones_sync_at_once_over_tls() {
    let took = phones_at_once("three", 3, 10, Duration::from_secs(30));
    eprintln!("3 phones × 10 notes: {took:?}");
}

#[test]
fn eight_phones_sync_at_once_over_tls() {
    let took = phones_at_once("eight", 8, 10, Duration::from_secs(30));
    eprintln!("8 phones × 10 notes: {took:?}");
}
