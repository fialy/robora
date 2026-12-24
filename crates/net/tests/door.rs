//! Refusals at the door: a body no route takes is refused by the front
//! before the hub sees it, and a refused body the device then never sends
//! holds up none of the hub's workers.

use learning_skills_net::{HubServer, MAX_ANNOUNCED_BODY, Options, pair};
use learning_skills_store::{assets, log, open_at};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};

struct Mac {
    server: HubServer,
    addr: String,
    token: String,
}

/// A Mac's hub with one picture, and a phone paired with it.
fn mac(name: &str) -> Mac {
    let dir = std::env::temp_dir().join(format!("lsa-net-door-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/a.png"), learning_skills_hub::testing::TINY_PNG).unwrap();
    let db = dir.join("library.db");
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db, "Test Mac", "hub-door", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", server.port);
    let token = pair(&addr, &server.new_code(), "phone", "Phone").unwrap().token;
    Mac { server, addr, token }
}

/// A PUT's head with no body after it: the connection, kept open.
fn stall(addr: &str, target: &str, length: u64, token: Option<&str>) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    s.write_all(format!("PUT {target} HTTP/1.1\r\nHost: x\r\n{auth}X-Sha256: 00\r\nContent-Length: {length}\r\n\r\n").as_bytes()).unwrap();
    s
}

/// The first line of the answer on `s`, as soon as it comes (not to the
/// end: the server may wait for the body).
fn status_line(s: &mut TcpStream) -> String {
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    while !out.windows(2).any(|w| w == b"\r\n") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "closed before an answer");
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&out).lines().next().unwrap().to_string()
}

fn get(m: &Mac, target: &str) -> String {
    let mut s = TcpStream::connect(&m.addr).unwrap();
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n", m.token).as_bytes()).unwrap();
    status_line(&mut s)
}

/// Four devices refused by their length (or their token) that then send
/// nothing hold up no worker: a fifth request is answered at once, and
/// the hub stops without waiting for them. (Every worker used to wait,
/// throwing a body away, until the front's idle close.) One that sends
/// its body after all hears its refusal.
#[test]
fn senders_that_stall_after_a_refusal_hold_up_nothing() {
    let m = mac("stall");
    // Through the door (under `MAX_ANNOUNCED_BODY`), refused by the hub:
    // an SVG over its own cap, and a picture with no token.
    let over = assets::MAX_SVG_BYTES + 1;
    assert!(over < MAX_ANNOUNCED_BODY);
    let mut held: Vec<TcpStream> = (0..3).map(|i| stall(&m.addr, &format!("/v1/assets/s{i}.svg"), over, Some(&m.token))).collect();
    let small = 1 << 20;
    held.push(stall(&m.addr, "/v1/assets/s9.png", small, None));
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    assert!(get(&m, "/v1/hello").starts_with("HTTP/1.1 200"));
    assert!(get(&m, "/v1/assets/a.png").starts_with("HTTP/1.1 200"));
    assert!(t0.elapsed() < Duration::from_secs(2), "answered after {:?}", t0.elapsed());
    held[0].write_all(&vec![0u8; over as usize]).unwrap();
    assert!(status_line(&mut held[0]).starts_with("HTTP/1.1 413"));
    held[3].write_all(&vec![0u8; small as usize]).unwrap();
    let line = status_line(&mut held[3]);
    assert!(line.starts_with("HTTP/1.1 401"), "{line}");
    let t0 = Instant::now();
    drop(m.server);
    assert!(t0.elapsed() < Duration::from_secs(5), "stopped after {:?}", t0.elapsed());
    drop(held);
}

/// A length no route takes (2^60 bytes, with no token) is refused by the
/// front and never reaches the hub, whose server used to set that much
/// memory aside to throw the body away, and abort the app.
#[test]
fn a_length_no_route_takes_is_refused_at_the_door() {
    let m = mac("huge");
    let mut s = stall(&m.addr, "/v1/assets/a.png", 1 << 60, None);
    let line = status_line(&mut s);
    assert!(line.starts_with("HTTP/1.1 413"), "{line}");
    // Just over the longest a route takes, with a token: refused there too.
    let mut s = stall(&m.addr, "/v1/assets/b.png", MAX_ANNOUNCED_BODY + 1, Some(&m.token));
    assert!(status_line(&mut s).starts_with("HTTP/1.1 413"));
    assert!(get(&m, "/v1/hello").starts_with("HTTP/1.1 200"), "the hub is still there");
    drop(m.server);
}
