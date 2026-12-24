//! Plain HTTP reaches the hub through the same front as HTTPS
//! (body-deadlines.md, the hub, step 2): its connections are capped as
//! the TLS front's are, and everything else is as before.

use learning_skills_net::{HttpTransport, HubServer, Options, hello, pair};
use learning_skills_sync::sync_once;
use learning_skills_store::{log, open_at, write_meta_in};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-front-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db")
}

fn hub(name: &str) -> (HubServer, String) {
    hub_with(name, |_| {})
}

fn hub_with(name: &str, set: impl FnOnce(&mut Options)) -> (HubServer, String) {
    let path = scratch(name);
    let conn = open_at(&path).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    set(&mut o);
    let h = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", h.port);
    (h, addr)
}

/// 16 connections at once, as the TLS front allows: one more hears
/// "busy, try again" (503, Retry-After), not a bare close a phone would
/// take for "offline"; when a place is free, its next sync works.
#[test]
fn plain_http_connections_are_capped_and_the_next_one_hears_busy() {
    let (h, addr) = hub("cap");
    let p = pair(&addr, &h.new_code(), "phone", "Phone").unwrap();
    assert_eq!(hello(&addr).unwrap().hub_id, "hub-1");
    let held: Vec<TcpStream> = (0..16).map(|_| TcpStream::connect(&addr).unwrap()).collect();
    std::thread::sleep(Duration::from_millis(300));
    let mut c = TcpStream::connect(&addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    let text = String::from_utf8_lossy(&got).to_string();
    assert!(text.starts_with("HTTP/1.1 503"), "{text:?}");
    assert!(text.contains("Retry-After: 2") && text.contains("\"error\":\"busy\""), "{text}");
    drop(held);
    std::thread::sleep(Duration::from_millis(300));
    let phone = learning_skills_store::open_in_memory().unwrap();
    write_meta_in(&phone, log::META_DEVICE_NAME, "Phone").unwrap();
    log::enable_sync(&phone, Some(&p.library_id)).unwrap();
    sync_once(&phone, &HttpTransport::new(&addr, &p.token)).unwrap();
}
