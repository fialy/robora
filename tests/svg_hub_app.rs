//! 2c (c), end to end: a real hub whose SVGs go to the real helper (this
//! app's binary started as it). A bad SVG uploaded is refused as
//! `not_a_picture`, the hub goes on, and a good one after it is kept.

use learning_skills_net::{HubServer, Options, pair};
use learning_skills_pictures::helper::{HELPER_ARG, Limits, SharedHelper, SvgHelper};
use learning_skills_store::{assets::sha256_hex, log, open_at};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::sync::Arc;

fn put(addr: &str, token: &str, name: &str, body: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    let head = format!(
        "PUT /v1/assets/{name} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nX-Sha256: {}\r\nContent-Length: {}\r\n\r\n",
        sha256_hex(body),
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split(' ').nth(1).unwrap().parse().unwrap();
    (status, out)
}

/// Three clip paths in a circle: crashes usvg on any stack.
fn circle() -> Vec<u8> {
    let mut b = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs>"#);
    for i in 0..3 {
        b += &format!(r#"<clipPath id="a{i}"><rect width="10" height="10" clip-path="url(#a{})"/></clipPath>"#, (i + 1) % 3);
    }
    b += r#"</defs><rect width="50" height="50" clip-path="url(#a0)"/></svg>"#;
    b.into_bytes()
}

#[test]
fn a_bad_svg_upload_is_refused_by_the_real_helper_and_a_good_one_kept() {
    let dir = std::env::temp_dir().join(format!("lsk-svg-hub-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let db = dir.join("library.db");
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db.clone(), "Test Mac", "hub-svg", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let helper = SvgHelper::new(env!("CARGO_BIN_EXE_learning-skills-app").into(), vec![HELPER_ARG.into()], Limits::default());
    o.svg = Arc::new(SharedHelper::new(helper));
    let server = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", server.port);
    let token = pair(&addr, &server.new_code(), "phone", "Phone").unwrap().token;
    let (st, body) = put(&addr, &token, "bad.svg", &circle());
    assert_eq!(st, 400, "{body}");
    assert!(body.contains("not_a_picture"), "{body}");
    assert!(!dir.join("assets/bad.svg").exists());
    let good = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;
    let (st, body) = put(&addr, &token, "good.svg", good);
    assert_eq!(st, 200, "{body}");
    assert_eq!(std::fs::read(dir.join("assets/good.svg")).unwrap(), good);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
