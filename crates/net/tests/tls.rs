//! Sync over HTTPS (design §9 step 2): the Mac's hub on 127.0.0.1 behind a
//! small TLS front, as Caddy will be in front of the server, with a test
//! certificate made for each run. No key is kept in the repo.

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_net::{HttpTransport, HubServer, Options, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Transport, TransportError, sync_once};
use rusqlite::Connection;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-tls-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db")
}

/// A self-signed certificate for 127.0.0.1 and localhost: (its DER, the
/// server's config).
fn test_certificate() -> (Vec<u8>, Arc<rustls::ServerConfig>) {
    let ck = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()]).unwrap();
    let der = ck.cert.der().to_vec();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.key_pair.serialize_der()));
    #[allow(deprecated)] // ring, as the client uses (see client.rs)
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(der.clone())], key)
        .unwrap();
    (der, Arc::new(config))
}

/// What the TLS front does with each request.
#[derive(Clone, Copy)]
enum Behind {
    /// Pass it to the hub on this port (one request per connection).
    Hub(u16),
    /// Answer with this, whatever was asked.
    Fixed(&'static str),
}

/// One HTTP/1.1 request from `s`: its head and body.
fn read_request(s: &mut impl Read) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8(buf).ok()?;
    let len = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")).map(|(_, v)| v.trim().parse::<usize>().unwrap_or(0)))
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).ok()?;
    Some((head, body))
}

/// A TLS front on 127.0.0.1; its port.
fn tls_front(config: Arc<rustls::ServerConfig>, behind: Behind) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            let config = config.clone();
            std::thread::spawn(move || {
                let conn = rustls::ServerConnection::new(config).unwrap();
                let mut tls = rustls::StreamOwned::new(conn, tcp);
                let Some((head, body)) = read_request(&mut tls) else { return };
                let answer = match behind {
                    Behind::Fixed(a) => a.as_bytes().to_vec(),
                    Behind::Hub(hub) => {
                        // One request per connection, so the answer ends at EOF.
                        let head = head.replacen("\r\n", "\r\nConnection: close\r\n", 1);
                        let mut up = TcpStream::connect(("127.0.0.1", hub)).unwrap();
                        up.write_all(head.as_bytes()).unwrap();
                        up.write_all(&body).unwrap();
                        let mut answer = Vec::new();
                        up.read_to_end(&mut answer).unwrap();
                        answer
                    }
                };
                let _ = tls.write_all(&answer);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    port
}

fn mac(path: &std::path::Path) -> (Connection, HubServer) {
    let conn = open_at(path).unwrap();
    let mut lib = Library::new();
    let a = lib.add_for_tests("On the Mac", None);
    lib.get_mut(a).unwrap().blocks = from_markdown("mac text");
    lib.mark_dirty(a);
    save_changes_in(&conn, &mut lib, 1).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path.to_path_buf(), "Test Mac", "hub-tls", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    (conn, HubServer::start(o).unwrap())
}

/// A phone paired with the hub (over plain http on 127.0.0.1): its
/// database and token.
fn phone(server: &HubServer, name: &str) -> (Connection, String) {
    let p = pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), name, name).unwrap();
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

fn titles(conn: &Connection) -> Vec<String> {
    let lib = read_library(conn).unwrap();
    let mut t: Vec<String> = lib.roots().iter().map(|&id| lib.get(id).unwrap().title.text.clone()).collect();
    t.sort();
    t
}

/// Changes here that the hub hasn't accepted yet.
fn unpushed(conn: &Connection) -> usize {
    log::pending(conn).unwrap().iter().filter(|(_, _, pushed)| !pushed).count()
}

#[test]
fn two_phones_sync_over_https_with_a_trusted_certificate() {
    let (_mac_conn, server) = mac(&scratch("sync"));
    let (der, config) = test_certificate();
    let port = tls_front(config, Behind::Hub(server.port));
    let addr = format!("https://127.0.0.1:{port}");

    let (c1, k1) = phone(&server, "Phone 1");
    let (c2, k2) = phone(&server, "Phone 2");
    let t1 = HttpTransport::with_trusted_certificate(&addr, &k1, &der);
    let t2 = HttpTransport::with_trusted_certificate(&addr, &k2, &der);

    add_note(&c1, "Sent over TLS", "secret-ish");
    assert!(unpushed(&c1) > 0);
    sync_once(&c1, &t1).unwrap();
    assert_eq!(unpushed(&c1), 0, "marked pushed once the hub accepted it");
    sync_once(&c2, &t2).unwrap();
    assert!(titles(&c2).contains(&"Sent over TLS".to_string()), "{:?}", titles(&c2));

    // Pictures go the same way.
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
fn an_untrusted_certificate_is_refused_and_nothing_is_marked_pushed() {
    let (_mac_conn, server) = mac(&scratch("untrusted"));
    let (_der, config) = test_certificate();
    let port = tls_front(config, Behind::Hub(server.port));
    let (c1, k1) = phone(&server, "Phone 1");
    add_note(&c1, "Waits", "here");
    let before = unpushed(&c1);

    // Mozilla's roots don't know the test certificate.
    let t = HttpTransport::new(&format!("https://127.0.0.1:{port}"), &k1);
    assert_eq!(t.pull(None, 10).unwrap_err(), TransportError::Offline);
    assert!(sync_once(&c1, &t).is_err());
    assert_eq!(unpushed(&c1), before);
    // Nor does another test certificate.
    let (other, _) = test_certificate();
    let t = HttpTransport::with_trusted_certificate(&format!("https://127.0.0.1:{port}"), &k1, &other);
    assert!(sync_once(&c1, &t).is_err());
    assert_eq!(unpushed(&c1), before);
}

#[test]
fn plain_http_to_the_internet_is_refused_and_nothing_is_marked_pushed() {
    let c = open_in_memory().unwrap();
    log::enable_sync(&c, Some("lib")).unwrap();
    add_note(&c, "Stays here", "x");
    let before = unpushed(&c);
    assert!(before > 0);
    let start = Instant::now();
    let err = sync_once(&c, &HttpTransport::new("http://203.0.113.7:80", "token")).unwrap_err();
    assert!(err.to_string().contains("https"), "{err}");
    assert_eq!(unpushed(&c), before);
    assert!(start.elapsed() < Duration::from_millis(500), "never connected: {:?}", start.elapsed());
}

#[test]
fn a_redirect_is_not_followed() {
    // An https server sending us on to plain http elsewhere: the token
    // and the notes must not follow it.
    let (der, config) = test_certificate();
    let port = tls_front(config, Behind::Fixed("HTTP/1.1 302 Found\r\nLocation: http://203.0.113.7/v1/changes\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    let t = HttpTransport::with_trusted_certificate(&format!("https://127.0.0.1:{port}"), "token", &der);
    let start = Instant::now();
    assert!(matches!(t.pull(None, 10), Err(TransportError::Permanent(_))));
    assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
}

#[test]
fn a_bad_trusted_certificate_fails_every_call() {
    let t = HttpTransport::with_trusted_certificate("https://127.0.0.1:9", "token", b"not a certificate");
    assert!(matches!(t.pull(None, 10), Err(TransportError::Permanent(_))));
}
