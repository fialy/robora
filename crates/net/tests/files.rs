//! File blocks' files over the Mac's hub (file-sync.md, step 2):
//! `GET`/`PUT /v1/assets/files%2F<name>`, behind the same token as the
//! pictures, checked as the server checks them, and names that try to
//! leave `assets/files/` (sent as raw bytes, so no client tidies them).

use learning_skills_net::{BodyLimits, HubServer, Options, pair};
use learning_skills_store::assets::{self, sha256_hex};
use learning_skills_store::{files, log, open_at};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-net-files-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Mac {
    dir: PathBuf,
    server: HubServer,
    addr: String,
    token: String,
}

/// A Mac with a secret next to its database and one in its assets
/// folder, and its hub; a phone paired with it.
fn mac(name: &str) -> Mac {
    mac_with(name, BodyLimits::default())
}

fn mac_with(name: &str, bodies: BodyLimits) -> Mac {
    let dir = scratch(name);
    let db = dir.join("library.db");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("secret.pdf"), b"%PDF-1.4 the Mac's own").unwrap();
    std::fs::write(dir.join("assets/secret.pdf"), b"%PDF-1.4 not a file block's").unwrap();
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.bodies = bodies;
    let server = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", server.port);
    let token = pair(&addr, &server.new_code(), "phone", "Phone").unwrap().token;
    Mac { dir, server, addr, token }
}

/// One raw request: (status, headers, body).
fn raw(addr: &str, method: &str, target: &[u8], headers: &[(&str, String)], body: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut s = TcpStream::connect(addr).unwrap();
    let mut req = Vec::new();
    req.extend_from_slice(method.as_bytes());
    req.push(b' ');
    req.extend_from_slice(target);
    req.extend_from_slice(b" HTTP/1.1\r\nHost: x\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    req.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
    req.extend_from_slice(body);
    // A refused upload may be answered before it's all sent.
    let _ = s.write_all(&req);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").expect("a response");
    let head = String::from_utf8_lossy(&out[..split]).to_string();
    let mut lines = head.lines();
    let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    (status, headers, out[split + 4..].to_vec())
}

fn auth(m: &Mac) -> Vec<(&'static str, String)> {
    vec![("Authorization", format!("Bearer {}", m.token))]
}

fn get(m: &Mac, target: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    raw(&m.addr, "GET", target.as_bytes(), &auth(m), b"")
}

/// `name` is as it goes in the URL (`files%2F…`).
fn put(m: &Mac, name: &str, bytes: &[u8], sha: &str) -> (u16, Vec<u8>) {
    let mut h = auth(m);
    h.push(("X-Sha256", sha.to_string()));
    let (st, _, body) = raw(&m.addr, "PUT", format!("/v1/assets/{name}").as_bytes(), &h, bytes);
    (st, body)
}

fn header<'a>(h: &'a [(String, String)], k: &str) -> Option<&'a str> {
    h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

/// A file block's name for `bytes`: its hash's first 8 hex, then `rest`.
fn named(bytes: &[u8], rest: &str) -> String {
    format!("{}-{rest}", &sha256_hex(bytes)[..8])
}

fn pdf(n: u8) -> Vec<u8> {
    let mut b = b"%PDF-1.4\n".to_vec();
    b.extend(std::iter::repeat_n(b'a' + n, 300));
    b
}

/// Everything under `dir`, as relative paths.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p.clone());
            }
            out.push(p.strip_prefix(dir).unwrap().to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

#[test]
fn the_hub_says_it_takes_files() {
    let m = mac("hello");
    let (st, _, body) = get(&m, "/v1/hello");
    assert_eq!(st, 200);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["files"], 1, "{v}");
    drop(m.server);
}

#[test]
fn a_pdf_goes_up_and_comes_down() {
    let m = mac("up-down");
    let bytes = pdf(1);
    let name = named(&bytes, "Lecture notes.pdf");
    let url = format!("files%2F{}", name.replace(' ', "%20"));
    let (st, body) = put(&m, &url, &bytes, &sha256_hex(&bytes));
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["name"], format!("files/{name}"));
    // In assets/files/, recorded under its wire name.
    assert_eq!(std::fs::read(m.dir.join("assets/files").join(&name)).unwrap(), bytes);
    let conn = open_at(&m.dir.join("library.db")).unwrap();
    let row = assets::get(&conn, &format!("files/{name}")).unwrap().expect("a row");
    assert_eq!((row.have, row.pushed, row.sha256.as_deref()), (true, true, Some(sha256_hex(&bytes).as_str())));
    // And down, as a download that's only what it says.
    let (st, h, got) = get(&m, &format!("/v1/assets/{url}"));
    assert_eq!(st, 200);
    assert_eq!(got, bytes);
    assert_eq!(header(&h, "content-type"), Some("application/octet-stream"));
    assert_eq!(header(&h, "content-disposition"), Some("attachment"));
    assert_eq!(header(&h, "x-sha256"), Some(sha256_hex(&bytes).as_str()));
    assert_eq!(header(&h, "x-content-type-options"), Some("nosniff"));
    assert_eq!(header(&h, "content-security-policy"), Some("sandbox"));
    // The same again: fine, nothing changes.
    assert_eq!(put(&m, &url, &bytes, &sha256_hex(&bytes)).0, 200);
    // In the list, for the other devices.
    let (_, _, body) = get(&m, "/v1/assets?since=0");
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(v["assets"].as_array().unwrap().iter().any(|a| a["name"] == format!("files/{name}")), "{v}");
    // `as=png` is for pictures.
    assert_eq!(get(&m, &format!("/v1/assets/{url}?as=png&w=10")).0, 400);
    drop(m.server);
}

/// What the server refuses, the Mac's hub refuses too, and nothing is
/// written anywhere.
#[test]
fn a_bad_file_is_refused() {
    let m = mac("bad");
    let before = tree(&m.dir);
    let bytes = pdf(2);
    let name = named(&bytes, "a.pdf");
    let url = format!("files%2F{name}");
    // No token, either way.
    assert_eq!(raw(&m.addr, "PUT", format!("/v1/assets/{url}").as_bytes(), &[("X-Sha256", sha256_hex(&bytes))], &bytes).0, 401);
    assert_eq!(raw(&m.addr, "GET", format!("/v1/assets/{url}").as_bytes(), &[], b"").0, 401);
    // No hash, a wrong one, a cut-off upload.
    let mut h = auth(&m);
    h.push(("Content-Type", "application/pdf".into()));
    assert_eq!(raw(&m.addr, "PUT", format!("/v1/assets/{url}").as_bytes(), &h, &bytes).0, 400, "no X-Sha256");
    assert_eq!(put(&m, &url, &bytes, "00").0, 400);
    assert_eq!(put(&m, &url, &bytes[..100], &sha256_hex(&bytes)).0, 400);
    // A script named as a PDF; a kind the library doesn't keep; a name
    // that isn't its own hash's.
    let script = b"#!/bin/sh\nrm -rf ~\n".to_vec();
    assert_eq!(put(&m, &format!("files%2F{}", named(&script, "run.pdf")), &script, &sha256_hex(&script)).0, 400);
    assert_eq!(put(&m, &format!("files%2F{}", named(&script, "run.sh")), &script, &sha256_hex(&script)).0, 400);
    assert_eq!(put(&m, "files%2F00000000-a.pdf", &bytes, &sha256_hex(&bytes)).0, 400);
    // Over 50 MB: refused before it's read.
    let mut big = pdf(3);
    big.resize(files::MAX_BYTES + 1, b'a');
    assert_eq!(put(&m, &format!("files%2F{}", named(&big, "big.pdf")), &big, &sha256_hex(&big)).0, 413);
    assert_eq!(tree(&m.dir).into_iter().filter(|p| !p.starts_with("library.db")).collect::<Vec<_>>(), before.into_iter().filter(|p| !p.starts_with("library.db")).collect::<Vec<_>>(), "nothing written");
    drop(m.server);
}

/// Every name that would leave `assets/files/`: refused (400 or 404), and
/// nothing outside is read or written.
#[test]
fn names_that_leave_the_files_folder_are_refused() {
    let m = mac("traversal");
    let bytes = pdf(4);
    let sha = sha256_hex(&bytes);
    let attempts: Vec<&[u8]> = vec![
        b"/v1/assets/files%2F..%2Fsecret.pdf",
        b"/v1/assets/files%2F..%2F..%2Fsecret.pdf",
        b"/v1/assets/files%2F%2e%2e%2Fsecret.pdf",
        b"/v1/assets/files/../secret.pdf",
        b"/v1/assets/files%2Fsub%2Fx.pdf",
        b"/v1/assets/files%2F.hidden.pdf",
        b"/v1/assets/files%2F",
        b"/v1/assets/files%2Fa%5Cb.pdf",
        b"/v1/assets/files%2Fa%3Ab.pdf",
        b"/v1/assets/files%2Fa%00.pdf",
    ];
    let before = tree(&m.dir);
    for target in attempts {
        let (st, _, body) = raw(&m.addr, "GET", target, &auth(&m), b"");
        assert!(st == 400 || st == 404, "GET {}: {st}", String::from_utf8_lossy(target));
        assert!(!body.windows(4).any(|w| w == b"%PDF"), "GET {} read a file", String::from_utf8_lossy(target));
        let mut h = auth(&m);
        h.push(("X-Sha256", sha.clone()));
        let st = raw(&m.addr, "PUT", target, &h, &bytes).0;
        assert!(st == 400 || st == 404, "PUT {}: {st}", String::from_utf8_lossy(target));
    }
    assert_eq!(std::fs::read(m.dir.join("secret.pdf")).unwrap(), b"%PDF-1.4 the Mac's own");
    let after: Vec<String> = tree(&m.dir).into_iter().filter(|p| !p.starts_with("library.db")).collect();
    assert_eq!(after, before.into_iter().filter(|p| !p.starts_with("library.db")).collect::<Vec<_>>(), "nothing written");
    drop(m.server);
}

/// A link put in `assets/files/` is never read through, and never
/// written through.
#[test]
fn a_link_in_the_files_folder_is_never_followed() {
    let m = mac("link");
    let dir = m.dir.join("assets/files");
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = pdf(5);
    let name = named(&bytes, "x.pdf");
    std::os::unix::fs::symlink(m.dir.join("secret.pdf"), dir.join(&name)).unwrap();
    let url = format!("/v1/assets/files%2F{name}");
    assert_eq!(get(&m, &url).0, 404);
    assert!(put(&m, &format!("files%2F{name}"), &bytes, &sha256_hex(&bytes)).0 >= 400);
    assert_eq!(std::fs::read(m.dir.join("secret.pdf")).unwrap(), b"%PDF-1.4 the Mac's own", "not written through");
    // The folder itself a link: nothing goes in.
    std::fs::remove_dir_all(&dir).unwrap();
    let elsewhere = m.dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    assert!(put(&m, &format!("files%2F{name}"), &bytes, &sha256_hex(&bytes)).0 >= 400);
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    drop(m.server);
}

/// A device that doesn't know files is unaffected: its pictures go up
/// and come down as before, next to a file.
#[test]
fn pictures_are_as_before() {
    let m = mac("pictures");
    let file = pdf(6);
    assert_eq!(put(&m, &format!("files%2F{}", named(&file, "f.pdf")), &file, &sha256_hex(&file)).0, 200);
    let mut img = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255])).write_to(&mut img, image::ImageFormat::Png).unwrap();
    let png = img.into_inner();
    assert_eq!(put(&m, "c0ffee00-p.png", &png, &sha256_hex(&png)).0, 200);
    assert_eq!(std::fs::read(m.dir.join("assets/c0ffee00-p.png")).unwrap(), png);
    let (st, h, got) = get(&m, "/v1/assets/c0ffee00-p.png");
    assert_eq!((st, got), (200, png));
    assert_eq!(header(&h, "content-type"), Some("image/png"));
    // A picture's name can't reach into files/ either.
    assert!(get(&m, "/v1/assets/files").0 >= 400);
    drop(m.server);
}

/// A file's upload that stalls is cut off at its body's deadline (here
/// 1 s, the front's, as for any request): 408 or the connection closed,
/// the hub's worker free again, and nothing in `assets/files/`.
#[test]
fn a_stalled_upload_is_cut_off_and_leaves_nothing() {
    let m = mac_with("stall", BodyLimits { base: std::time::Duration::from_secs(1), ..BodyLimits::default() });
    let bytes = pdf(7);
    let name = named(&bytes, "slow.pdf");
    let mut c = TcpStream::connect(&m.addr).unwrap();
    let head = format!(
        "PUT /v1/assets/files%2F{name} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nX-Sha256: {}\r\nContent-Length: {}\r\n\r\n",
        m.token,
        sha256_hex(&bytes),
        bytes.len()
    );
    let sent = std::time::Instant::now();
    c.write_all(head.as_bytes()).unwrap();
    c.write_all(&bytes[..20]).unwrap();
    // Then nothing.
    c.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let mut got = Vec::new();
    let _ = c.read_to_end(&mut got);
    let text = String::from_utf8_lossy(&got);
    assert!(text.is_empty() || text.starts_with("HTTP/1.1 408"), "{text}");
    assert!(sent.elapsed() < std::time::Duration::from_secs(5), "cut off at its deadline: {:?}", sent.elapsed());
    assert!(tree(&m.dir.join("assets")).iter().all(|p| !p.starts_with("files/")), "{:?}", tree(&m.dir.join("assets")));
    // The hub goes on: the same file, sent whole, goes in.
    assert_eq!(put(&m, &format!("files%2F{name}"), &bytes, &sha256_hex(&bytes)).0, 200);
    drop(m.server);
}

/// An upload a crash cut off, left in `assets/files/` over an hour, is
/// removed when the hub starts; a fresh one and anything else stay.
#[test]
fn old_cut_off_file_uploads_are_removed_when_the_hub_starts() {
    let dir = scratch("sweep");
    let files_dir = dir.join("assets/files");
    std::fs::create_dir_all(&files_dir).unwrap();
    let old = std::fs::File::create(files_dir.join(".upload-old")).unwrap();
    old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600)).unwrap();
    std::fs::write(files_dir.join(".upload-fresh"), b"x").unwrap();
    let kept = std::fs::File::create(files_dir.join("12345678-kept.pdf")).unwrap();
    kept.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600)).unwrap();
    let db = dir.join("library.db");
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db, "Test Mac", "hub-sweep", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    let mut left: Vec<String> = std::fs::read_dir(&files_dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, [".upload-fresh", "12345678-kept.pdf"]);
    drop(server);
}

/// Other bytes already under a file's name (planted there; a device's
/// own name is led by its hash): refused as a conflict, not "moved",
/// which a device reads as the hub having moved. The file there stays.
#[test]
fn other_bytes_under_a_name_are_a_conflict_not_a_move() {
    let m = mac("conflict");
    let bytes = pdf(4);
    let name = named(&bytes, "a.pdf");
    let dir = m.dir.join("assets/files");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(&name), pdf(5)).unwrap();
    let (st, body) = put(&m, &format!("files%2F{name}"), &bytes, &sha256_hex(&bytes));
    assert_eq!(st, 409, "{}", String::from_utf8_lossy(&body));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["error"], "conflict", "{v}");
    assert_eq!(std::fs::read(dir.join(&name)).unwrap(), pdf(5), "the file there stays");
    drop(m.server);
}
