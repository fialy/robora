//! The plain front against a hub that answers at once and closes without
//! reading (a refused upload): the device hears the answer, and one that
//! keeps sending is closed in time.

use super::{Front, Rules};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};
use std::sync::Arc;

const REFUSED: &[u8] = b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// A hub that, for each connection, reads the head, answers 413 at once
/// and closes, never reading the body.
fn refusing_hub() -> std::net::SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut c = c;
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut b).is_ok_and(|n| n == 1) {
                head.push(b[0]);
            }
            let _ = c.write_all(REFUSED);
            let _ = c.shutdown(Shutdown::Both);
        }
    });
    addr
}

fn front(refused_read: Duration) -> (Front, String) {
    let rules = Rules { idle: Duration::from_secs(120), head: Duration::from_secs(120), refused_read, bodies: Default::default() };
    let f = Front::plain(IpAddr::V4(Ipv4Addr::LOCALHOST), 0, 16, rules, refusing_hub()).unwrap();
    let addr = format!("127.0.0.1:{}", f.port);
    (f, addr)
}

/// 8 MB in one go, more than the sockets hold, to a hub that refuses it
/// unread: the whole upload is taken (and thrown away), and the device
/// reads the 413, not a broken pipe.
#[test]
fn a_big_upload_refused_unread_still_hears_the_answer() {
    let (_f, addr) = front(Duration::from_secs(30));
    for _ in 0..3 {
        let mut c = TcpStream::connect(&addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let body = vec![b'z'; 8 << 20];
        let mut req = format!("PUT /v1/assets/a.png HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        req.extend_from_slice(&body);
        c.write_all(&req).expect("the upload goes out whole");
        let mut got = Vec::new();
        let _ = c.read_to_end(&mut got);
        assert!(got.starts_with(b"HTTP/1.1 413"), "{:?}", String::from_utf8_lossy(&got[..got.len().min(80)]));
    }
}

/// After the refusal, a device that keeps sending a byte now and then is
/// closed at `refused_read` (here 1 s).
#[test]
fn a_device_that_keeps_sending_after_a_refusal_is_closed_in_time() {
    let (_f, addr) = front(Duration::from_secs(1));
    let mut c = TcpStream::connect(&addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    c.write_all(b"PUT /v1/assets/a.png HTTP/1.1\r\nHost: x\r\nContent-Length: 10000000\r\n\r\n").unwrap();
    let mut got = [0u8; 128];
    let n = c.read(&mut got).unwrap();
    assert!(got[..n].starts_with(b"HTTP/1.1 413"));
    let start = Instant::now();
    let closed = loop {
        if c.write_all(b"z").is_err() {
            break true;
        }
        if start.elapsed() > Duration::from_secs(15) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(closed && start.elapsed() < Duration::from_secs(5), "closed {closed} after {:?}", start.elapsed());
}

/// The TLS front, before the same refusing hub: the Mac's own key, and
/// a device pinned to it.
fn tls_front(name: &str) -> (Front, u16, Arc<rustls::ClientConfig>) {
    let dir = std::env::temp_dir().join(format!("lsa-front-tls-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = crate::HubKey::load_or_create(&dir.join("hub.key")).unwrap();
    let o = crate::TlsOptions::new(dir.join("hub.key"));
    let rules = Rules { idle: Duration::from_secs(120), head: Duration::from_secs(120), refused_read: Duration::from_secs(30), bodies: Default::default() };
    let f = Front::start(IpAddr::V4(Ipv4Addr::LOCALHOST), &o, key.server_config("hub-1").unwrap(), refusing_hub(), rules).unwrap();
    let port = f.port;
    (f, port, crate::tls::pinned_config(key.pin()).0)
}

fn tls_connect(port: u16, config: &Arc<rustls::ClientConfig>) -> rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let name = rustls::pki_types::ServerName::try_from("hub.invalid").unwrap();
    rustls::StreamOwned::new(rustls::ClientConnection::new(config.clone(), name).unwrap(), tcp)
}

/// Over TLS too, a big upload the hub refuses unread is taken whole and
/// the device reads the 413 (the front used to close both ways at once).
#[test]
fn over_tls_a_big_upload_refused_unread_still_hears_the_answer() {
    let (_f, port, config) = tls_front("big");
    for _ in 0..3 {
        let mut c = tls_connect(port, &config);
        let body = vec![b'z'; 8 << 20];
        let mut req = format!("PUT /v1/assets/a.png HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        req.extend_from_slice(&body);
        c.write_all(&req).expect("the upload goes out whole");
        c.flush().unwrap();
        let mut got = Vec::new();
        let _ = c.read_to_end(&mut got);
        assert!(got.starts_with(b"HTTP/1.1 413"), "{:?}", String::from_utf8_lossy(&got[..got.len().min(80)]));
    }
}

/// Over TLS, a head the front refuses gets the front's 400.
#[test]
fn over_tls_a_bad_head_is_refused() {
    let (_f, port, config) = tls_front("bad");
    let mut c = tls_connect(port, &config);
    c.write_all(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}").unwrap();
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    let text = String::from_utf8_lossy(&got);
    assert!(text.starts_with("HTTP/1.1 400") && text.contains("two Content-Length headers"), "{text}");
}

/// Over TLS, the head's time runs from the handshake's end: a device
/// that shakes hands and then says nothing is closed.
#[test]
fn over_tls_a_device_silent_after_the_handshake_is_closed() {
    let dir = std::env::temp_dir().join(format!("lsa-front-tls-silent-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = crate::HubKey::load_or_create(&dir.join("hub.key")).unwrap();
    let o = crate::TlsOptions::new(dir.join("hub.key"));
    let rules = Rules { idle: Duration::from_secs(120), head: Duration::from_secs(1), refused_read: Duration::from_secs(30), bodies: Default::default() };
    let _f = Front::start(IpAddr::V4(Ipv4Addr::LOCALHOST), &o, key.server_config("hub-1").unwrap(), refusing_hub(), rules).unwrap();
    let config = crate::tls::pinned_config(key.pin()).0;
    let mut c = tls_connect(_f.port, &config);
    while c.conn.is_handshaking() {
        c.conn.complete_io(&mut c.sock).unwrap();
    }
    let since = Instant::now();
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    assert!(since.elapsed() < Duration::from_secs(4), "{:?}", since.elapsed());
    assert!(got.is_empty());
}
