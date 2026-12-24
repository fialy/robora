//! The Mac's hub over TLS, pinned to its key (docs/design/hub-tls.md,
//! step 1): the hub's TLS port beside its HTTP one, a key file made in a
//! temporary folder (never the Keychain, never the real library), and
//! devices pinned by hand (pairing by QR comes later).

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_net::tls::IDENTITY_CHANGED;
use learning_skills_net::{HttpTransport, HubServer, Options, Pin, TlsOptions, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Transport, TransportError, sync_once};
use rusqlite::Connection;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-pinned-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn options(dir: &Path, key: &Path, tweak: impl FnOnce(&mut TlsOptions)) -> Options {
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path, "Test Mac", "hub-pinned-0123456789", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let mut t = TlsOptions::new(key.to_path_buf());
    tweak(&mut t);
    o.tls = Some(t);
    o
}

fn mac(dir: &Path) -> HubServer {
    HubServer::start(options(dir, &dir.join("hub-key.der"), |_| {})).unwrap()
}

/// A phone paired over HTTP on 127.0.0.1 (as today), then pinned by hand.
fn phone(server: &HubServer, name: &str) -> (Connection, HttpTransport) {
    let p = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), name, name).unwrap();
    let conn = open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    let t = HttpTransport::pinned(&format!("127.0.0.1:{}", server.tls_port.unwrap()), &p.token, &server.pin.unwrap());
    (conn, t)
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

fn texts(conn: &Connection) -> Vec<String> {
    let lib: Library = read_library(conn).unwrap();
    let mut t: Vec<String> = lib.roots().iter().map(|&id| lib.get(id).unwrap().title.text.clone()).collect();
    t.sort();
    t
}

fn unpushed(conn: &Connection) -> usize {
    log::pending(conn).unwrap().iter().filter(|(_, _, pushed)| !pushed).count()
}

/// Bytes the TLS port sends back to `sent` within a second, or until it closes.
fn raw(port: u16, sent: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    s.write_all(sent).unwrap();
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    got
}

#[test]
fn two_pinned_phones_sync_over_the_hubs_tls_port() {
    let dir = scratch("sync");
    let server = mac(&dir);
    assert_ne!(server.tls_port, Some(server.port));
    let (c1, t1) = phone(&server, "Phone 1");
    let (c2, t2) = phone(&server, "Phone 2");

    add_note(&c1, "Over TLS", "text");
    sync_once(&c1, &t1).unwrap();
    assert_eq!(unpushed(&c1), 0, "marked pushed once the hub accepted it");
    sync_once(&c2, &t2).unwrap();
    assert_eq!(texts(&c2), ["Over TLS"]);

    // A big note (1.5 MiB, under the 2 MiB push limit) streams through
    // the front both ways.
    let big = "x".repeat(3 << 19);
    add_note(&c1, "Big", &big);
    sync_once(&c1, &t1).unwrap();
    assert_eq!(unpushed(&c1), 0);
    sync_once(&c2, &t2).unwrap();
    assert_eq!(texts(&c2), ["Big", "Over TLS"]);

    // Pictures too.
    let img = image::RgbaImage::from_pixel(8, 5, image::Rgba([200, 30, 30, 255]));
    let mut pic = std::io::Cursor::new(Vec::new());
    img.write_to(&mut pic, image::ImageFormat::Png).unwrap();
    let pic = pic.into_inner();
    let sha = learning_skills_store::assets::sha256_hex(&pic);
    let name = format!("{sha}.png");
    t1.put_asset(&name, &pic, &sha).unwrap();
    assert_eq!(t2.get_asset(&name, None).unwrap().unwrap().bytes, pic);
}

#[test]
fn the_key_is_made_once_kept_private_and_pinned_across_restarts() {
    let dir = scratch("restart");
    let key = dir.join("hub-key.der");
    let server = mac(&dir);
    let pin = server.pin.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let (c1, _) = phone(&server, "Phone");
    let token_t = |s: &HubServer, tok: &str| HttpTransport::pinned(&format!("127.0.0.1:{}", s.tls_port.unwrap()), tok, &pin);
    let p = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), "P2", "P2").unwrap();
    server.stop();

    // Started again: a new certificate from the same key, the same pin;
    // the pinned device needs nothing.
    let server = HubServer::start(options(&dir, &key, |_| {})).unwrap();
    assert_eq!(server.pin, Some(pin));
    add_note(&c1, "After a restart", "x");
    // c1's own token went with `phone`; P2's is used here (same library).
    sync_once(&c1, &token_t(&server, &p.token)).unwrap();
    assert_eq!(unpushed(&c1), 0);
}

#[test]
fn a_new_key_makes_a_pinned_device_stop_and_keep_its_changes() {
    let dir = scratch("newkey");
    let server = mac(&dir);
    let (c1, t1) = phone(&server, "Phone");
    let tls_port = server.tls_port.unwrap();
    server.stop();
    std::fs::remove_file(dir.join("hub-key.der")).unwrap();
    // The same hub with a new key (a lost key file, a new Mac).
    let server = HubServer::start(options(&dir, &dir.join("hub-key.der"), |t| t.port = tls_port)).unwrap();
    assert_eq!(server.tls_port, Some(tls_port), "the same port, so the device reaches it");
    add_note(&c1, "Waits", "here");
    let before = unpushed(&c1);
    let err = sync_once(&c1, &t1).unwrap_err();
    assert_eq!(err.to_string(), TransportError::Permanent(IDENTITY_CHANGED.into()).to_string());
    assert_eq!(unpushed(&c1), before, "nothing marked pushed");
    assert!(server.hub().lock().unwrap().pull_rows(None, 100).unwrap().0.is_empty(), "nothing reached the hub");
}

#[test]
fn a_key_file_that_isnt_a_key_stops_the_start_and_is_left_alone() {
    let dir = scratch("badkey");
    let key = dir.join("hub-key.der");
    std::fs::write(&key, b"not a key").unwrap();
    assert!(HubServer::start(options(&dir, &key, |_| {})).is_err());
    assert_eq!(std::fs::read(&key).unwrap(), b"not a key", "not replaced: it is the Mac's identity");
}

#[test]
fn a_pinned_device_never_uses_plain_http() {
    let dir = scratch("downgrade");
    let server = mac(&dir);
    let pin = server.pin.unwrap();
    let c = open_in_memory().unwrap();
    log::enable_sync(&c, Some("lib")).unwrap();
    add_note(&c, "Stays here", "x");
    let before = unpushed(&c);
    // The hub's own HTTP port, given as http://: refused before connecting.
    let start = Instant::now();
    let t = HttpTransport::pinned(&format!("http://127.0.0.1:{}", server.port), "token", &pin);
    let err = sync_once(&c, &t).unwrap_err();
    assert!(err.to_string().contains("only https"), "{err}");
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(unpushed(&c), before);
    // (A bare host:port means https: the other tests sync that way.)
}

#[test]
fn plain_http_to_the_tls_port_gets_nothing_back() {
    let dir = scratch("plain");
    let server = mac(&dir);
    let got = raw(server.tls_port.unwrap(), b"GET /v1/hello HTTP/1.1\r\nHost: x\r\nX-Protocol: 1\r\n\r\n");
    let text = String::from_utf8_lossy(&got);
    assert!(!text.contains("HTTP/1.1") && !text.contains("hub-pinned"), "{text:?}");
}

#[test]
fn a_slow_handshake_is_cut_off() {
    let dir = scratch("slow");
    let server = HubServer::start(options(&dir, &dir.join("hub-key.der"), |t| t.handshake_timeout = Duration::from_millis(300))).unwrap();
    let start = Instant::now();
    let mut s = TcpStream::connect(("127.0.0.1", server.tls_port.unwrap())).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut b = [0u8; 16];
    // Says nothing: closed at the deadline, not left open.
    let n = s.read(&mut b).unwrap_or(0);
    assert_eq!(n, 0);
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(250) && took < Duration::from_secs(3), "{took:?}");
}

#[test]
fn connections_past_the_limit_are_closed_at_once() {
    let dir = scratch("limit");
    let server = HubServer::start(options(&dir, &dir.join("hub-key.der"), |t| t.handshake_timeout = Duration::from_secs(5))).unwrap();
    let port = server.tls_port.unwrap();
    // 16 connections mid-handshake hold every place.
    let held: Vec<TcpStream> = (0..16).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut b = [0u8; 16];
    assert_eq!(s.read(&mut b).unwrap_or(0), 0, "the 17th is closed");
    assert!(start.elapsed() < Duration::from_secs(1), "at once: {:?}", start.elapsed());
    // Once they go, a device gets in again.
    drop(held);
    std::thread::sleep(Duration::from_millis(300));
    let (c, t) = phone(&server, "Phone");
    add_note(&c, "In again", "x");
    sync_once(&c, &t).unwrap();
    assert_eq!(unpushed(&c), 0);
}

#[test]
fn the_pin_is_the_keys_and_shows_as_four_groups() {
    let dir = scratch("pin");
    let server = mac(&dir);
    let pin = server.pin.unwrap();
    assert_eq!(Pin::from_text(&pin.to_text()), Some(pin));
    let short = pin.short();
    assert_eq!(short.len(), 19);
    assert_eq!(short.split(' ').count(), 4);
}

/// TLS under trouble (case 3): another key on the same address and port
/// (a reused Bonjour name, a stand-in Mac) is refused before the token is
/// sent, and the refusal names no secret: not the token, not either pin.
#[test]
fn a_refusal_for_another_key_names_no_secret() {
    let dir = scratch("newkey-secrets");
    let server = mac(&dir);
    let p = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), "Phone", "Phone").unwrap();
    let (old_pin, tls_port) = (server.pin.unwrap(), server.tls_port.unwrap());
    server.stop();
    std::fs::remove_file(dir.join("hub-key.der")).unwrap();
    let server = HubServer::start(options(&dir, &dir.join("hub-key.der"), |t| t.port = tls_port)).unwrap();
    let new_pin = server.pin.unwrap();
    assert_ne!(old_pin.to_text(), new_pin.to_text());
    let t = HttpTransport::pinned(&format!("127.0.0.1:{tls_port}"), &p.token, &old_pin);
    let conn = open_in_memory().unwrap();
    log::enable_sync(&conn, Some(&p.library_id)).unwrap();
    add_note(&conn, "SYNC TEST waits", "here");
    let err = sync_once(&conn, &t).unwrap_err();
    let pull = t.pull(None, 1).unwrap_err();
    for shown in [err.to_string(), format!("{err:?}"), pull.to_string(), format!("{pull:?}")] {
        for secret in [p.token.as_str(), &old_pin.to_text(), &new_pin.to_text()] {
            assert!(!shown.contains(secret), "{shown:?} names a secret");
        }
    }
}
