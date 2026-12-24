//! Pictures over HTTP: `GET`/`PUT /v1/assets/<name>`, the list, `?as=png`,
//! and names that try to leave the assets folder (sent as raw bytes, so
//! no client tidies them first).

use learning_skills_net::{HubServer, Options, pair};
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use learning_skills_store::assets::{self, sha256_hex};
use learning_skills_store::{log, open_at};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-net-assets-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png(c: u8, w: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, w / 2 + 1, image::Rgba([c, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><circle cx="100" cy="50" r="40" fill="black"/></svg>"#;

/// The hub's SVG helper in a test (2c): drawn here, with the good files
/// the tests use, or answering as a helper that's bad, gone or slow.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Helper {
    Works,
    Bad,
    Gone,
    Slow,
    /// Waits until two calls are in, then answers both at once.
    Together,
    /// Panics (a bug on the hub's side).
    Panics,
}

#[derive(Default)]
struct FakeHelper {
    mode: std::sync::Mutex<Option<Helper>>,
    calls: std::sync::atomic::AtomicUsize,
    waiting: std::sync::Mutex<usize>,
    met: std::sync::Condvar,
}

impl FakeHelper {
    fn new(mode: Helper) -> std::sync::Arc<FakeHelper> {
        std::sync::Arc::new(FakeHelper { mode: std::sync::Mutex::new(Some(mode)), ..Default::default() })
    }
    fn set(&self, mode: Helper) {
        *self.mode.lock().unwrap() = Some(mode);
    }
    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn answer<T>(&self, ok: impl FnOnce() -> Option<T>) -> Result<T, HelperError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mode = self.mode.lock().unwrap().unwrap_or(Helper::Works);
        match mode {
            Helper::Bad => Err(HelperError::Bad("it crashed the helper".into())),
            Helper::Gone => Err(HelperError::Unavailable("it couldn't start".into())),
            Helper::Slow => {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                ok().ok_or_else(|| HelperError::Bad("no size".into()))
            }
            Helper::Works => ok().ok_or_else(|| HelperError::Bad("no size".into())),
            Helper::Panics => panic!("a bug in an SVG job"),
            Helper::Together => {
                let mut n = self.waiting.lock().unwrap();
                *n += 1;
                self.met.notify_all();
                while *n % 2 == 1 {
                    let (m, t) = self.met.wait_timeout(n, std::time::Duration::from_secs(3)).unwrap();
                    n = m;
                    if t.timed_out() {
                        break;
                    }
                }
                drop(n);
                ok().ok_or_else(|| HelperError::Bad("no size".into()))
            }
        }
    }
}

impl SvgPictures for FakeHelper {
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), HelperError> {
        self.answer(|| learning_skills_pictures::svg::in_process::size(bytes))
    }
    fn render(&self, bytes: &[u8], width: u32) -> Result<image::RgbaImage, HelperError> {
        self.answer(|| learning_skills_pictures::svg::in_process::render(bytes, width).ok())
    }
}

struct Mac {
    dir: PathBuf,
    server: HubServer,
    addr: String,
    token: String,
}

/// A Mac with two pictures in its assets folder, a secret next to the
/// database, and its hub; a phone paired with it.
fn mac(name: &str) -> Mac {
    mac_with(name, FakeHelper::new(Helper::Works))
}

fn mac_with(name: &str, svg: std::sync::Arc<FakeHelper>) -> Mac {
    let dir = scratch(name);
    let db = dir.join("library.db");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/aa11-shot.png"), png(1, 40)).unwrap();
    std::fs::write(dir.join("assets/drawing.svg"), SVG).unwrap();
    std::fs::write(dir.join("secret.png"), png(9, 4)).unwrap();
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.svg = svg;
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
    s.write_all(&req).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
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

fn put(m: &Mac, name: &str, bytes: &[u8], sha: &str) -> u16 {
    let mut h = auth(m);
    h.push(("X-Sha256", sha.to_string()));
    raw(&m.addr, "PUT", format!("/v1/assets/{name}").as_bytes(), &h, bytes).0
}

fn put_raw(m: &Mac, name: &str, bytes: &[u8], sha: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut h = auth(m);
    h.push(("X-Sha256", sha.to_string()));
    raw(&m.addr, "PUT", format!("/v1/assets/{name}").as_bytes(), &h, bytes)
}

fn header<'a>(h: &'a [(String, String)], k: &str) -> Option<&'a str> {
    h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[test]
fn a_picture_goes_up_and_comes_down() {
    let m = mac("get-put");
    // The Mac's own picture, by name (spaces and all), with its hash.
    let (st, h, body) = get(&m, "/v1/assets/aa11-shot.png");
    assert_eq!(st, 200);
    assert_eq!(body, png(1, 40));
    assert_eq!(header(&h, "etag"), Some(format!("\"{}\"", sha256_hex(&png(1, 40)))).as_deref());
    assert!(header(&h, "cache-control").is_some_and(|v| v.contains("immutable")));
    assert_eq!(header(&h, "content-type"), Some("image/png"));
    // Without a token: no.
    assert_eq!(raw(&m.addr, "GET", b"/v1/assets/aa11-shot.png", &[], b"").0, 401);
    assert_eq!(get(&m, "/v1/assets/nothere.png").0, 404);
    // Up from the phone: stored, recorded, and down again.
    let name = "c0ffee00-IMG 0001.png";
    let bytes = png(2, 30);
    assert_eq!(put(&m, "c0ffee00-IMG%200001.png", &bytes, &sha256_hex(&bytes)), 200);
    assert_eq!(std::fs::read(m.dir.join("assets").join(name)).unwrap(), bytes);
    let conn = open_at(&m.dir.join("library.db")).unwrap();
    let row = assets::get(&conn, name).unwrap().unwrap();
    assert_eq!((row.have, row.pushed, row.sha256.as_deref()), (true, true, Some(sha256_hex(&bytes).as_str())));
    assert_eq!(get(&m, "/v1/assets/c0ffee00-IMG%200001.png").2, bytes);
    // The same again: fine, nothing changes.
    assert_eq!(put(&m, "c0ffee00-IMG%200001.png", &bytes, &sha256_hex(&bytes)), 200);
    // The same name, other bytes: a conflict; the file is untouched.
    let other = png(3, 30);
    assert_eq!(put(&m, "c0ffee00-IMG%200001.png", &other, &sha256_hex(&other)), 409);
    assert_eq!(std::fs::read(m.dir.join("assets").join(name)).unwrap(), bytes);
    // The list: names and hashes.
    let (st, _, body) = get(&m, "/v1/assets?since=0");
    assert_eq!(st, 200);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let names: Vec<&str> = v["assets"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"aa11-shot.png") && names.contains(&name) && names.contains(&"drawing.svg"), "{names:?}");
    let cursor = v["next_cursor"].as_u64().unwrap();
    let (_, _, body) = get(&m, &format!("/v1/assets?since={cursor}"));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["assets"].as_array().unwrap().len(), 0);
    drop(m.server);
}

#[test]
fn a_bad_upload_is_refused() {
    let m = mac("bad-put");
    let before = files(&m.dir.join("assets"));
    let bytes = png(4, 30);
    // A wrong hash (a cut-off upload): 400, nothing written.
    assert_eq!(put(&m, "x1.png", &bytes[..bytes.len() / 2], &sha256_hex(&bytes)), 400);
    assert_eq!(put(&m, "x1.png", &bytes, "00"), 400);
    let mut h = auth(&m);
    h.push(("Content-Type", "image/png".into()));
    assert_eq!(raw(&m.addr, "PUT", b"/v1/assets/x1.png", &h, &bytes).0, 400, "no X-Sha256");
    // Not a picture, though named one.
    assert_eq!(put(&m, "x2.png", b"hello", &sha256_hex(b"hello")), 400);
    // Over the size limit: refused before it's read.
    let mut big = png(5, 30);
    big.resize(assets::MAX_BYTES as usize + 1, 0);
    assert_eq!(put(&m, "x3.png", &big, &sha256_hex(&big)), 413);
    assert_eq!(files(&m.dir.join("assets")), before);
    drop(m.server);
}

/// Every name that would leave the assets folder, or isn't a picture's:
/// refused (400 or 404), and nothing outside is read or written.
#[test]
fn names_that_leave_the_folder_are_refused() {
    let m = mac("traversal");
    let bytes = png(6, 30);
    let sha = sha256_hex(&bytes);
    let long = format!("{}.png", "x".repeat(197));
    let attempts: Vec<Vec<u8>> = vec![
        b"/v1/assets/../library.db".to_vec(),
        b"/v1/assets/../secret.png".to_vec(),
        b"/v1/assets/..%2Fsecret.png".to_vec(),
        b"/v1/assets/..%2fsecret.png".to_vec(),
        b"/v1/assets/%2e%2e%2Fsecret.png".to_vec(),
        b"/v1/assets/%2E%2E/secret.png".to_vec(),
        b"/v1/assets/assets/../../secret.png".to_vec(),
        b"/v1/assets//etc/passwd.png".to_vec(),
        b"/v1/assets/%2Fetc%2Fpasswd.png".to_vec(),
        b"/v1/assets/..%5Csecret.png".to_vec(),
        b"/v1/assets/..\\secret.png".to_vec(),
        b"/v1/assets/x%00.png".to_vec(),
        b"/v1/assets/x.png%00.svg".to_vec(),
        b"/v1/assets/.hidden.png".to_vec(),
        b"/v1/assets/%2Ehidden.png".to_vec(),
        b"/v1/assets/..".to_vec(),
        b"/v1/assets/.".to_vec(),
        b"/v1/assets/".to_vec(),
        format!("/v1/assets/{long}").into_bytes(),
        b"/v1/assets/library.db".to_vec(),
        b"/v1/assets/x.png.exe".to_vec(),
        b"/v1/assets/remote".to_vec(),
        b"/v1/assets/%ZZ.png".to_vec(),
    ];
    for (i, target) in attempts.iter().enumerate() {
        // Under the hub's rate limit (30 a second per device).
        if i % 12 == 11 {
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        let shown = String::from_utf8_lossy(target).to_string();
        let (st, _, body) = raw(&m.addr, "GET", target, &auth(&m), b"");
        assert!(matches!(st, 400 | 404), "GET {shown}: {st}");
        assert_ne!(body, png(9, 4), "GET {shown} read the secret");
        let mut h = auth(&m);
        h.push(("X-Sha256", sha.clone()));
        let (st, _, _) = raw(&m.addr, "PUT", target, &h, &bytes);
        assert!(matches!(st, 400 | 404), "PUT {shown}: {st}");
    }
    // Nothing was written anywhere.
    assert_eq!(files(&m.dir.join("assets")), 2, "the two pictures");
    assert_eq!(std::fs::read(m.dir.join("secret.png")).unwrap(), png(9, 4));
    let outside: Vec<_> = std::fs::read_dir(&m.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(outside.iter().all(|n| { let n = n.to_string_lossy(); n.starts_with("library.db") || n == "assets" || n == "audio" || n == "secret.png" }), "{outside:?}");
    assert_eq!(files(&m.dir.join("audio")), 0, "the recordings' folder, made empty at start");
    // A link inside the folder that points out of it is not followed.
    std::os::unix::fs::symlink(m.dir.join("secret.png"), m.dir.join("assets/link.png")).unwrap();
    assert!(matches!(get(&m, "/v1/assets/link.png").0, 400 | 404));
    drop(m.server);
}

/// `?as=png&w=`: an SVG drawn as a PNG that wide; a big picture shrunk.
#[test]
fn as_png_draws_an_svg_and_shrinks_a_picture() {
    let m = mac("as-png");
    let (st, h, body) = get(&m, "/v1/assets/drawing.svg?as=png&w=400");
    assert_eq!(st, 200);
    assert_eq!(header(&h, "content-type"), Some("image/png"));
    let img = image::load_from_memory_with_format(&body, image::ImageFormat::Png).unwrap();
    assert_eq!((img.width(), img.height()), (400, 200));
    // The circle's middle is drawn (dark), a corner is white.
    let rgb = img.to_rgb8();
    assert!(rgb.get_pixel(200, 100)[0] < 50);
    assert_eq!(rgb.get_pixel(2, 2).0, [255, 255, 255]);
    assert_eq!(header(&h, "x-sha256"), Some(sha256_hex(&body).as_str()));
    // A picture wider than asked: shrunk; narrower: as it is.
    let (_, _, small) = get(&m, "/v1/assets/aa11-shot.png?as=png&w=20");
    assert_eq!(image::load_from_memory(&small).unwrap().width(), 20);
    let (_, _, same) = get(&m, "/v1/assets/aa11-shot.png?as=png&w=4000");
    assert_eq!(image::load_from_memory(&same).unwrap().width(), 40);
    // A nonsense width: refused.
    assert_eq!(get(&m, "/v1/assets/drawing.svg?as=png&w=0").0, 400);
    drop(m.server);
}

/// Two phones over real HTTP: a photo made on one reaches the Mac's
/// folder and the other phone, by way of the note.
#[test]
fn a_photo_goes_through_the_mac_to_the_other_phone() {
    use learning_skills_core::format::markdown::from_markdown;
    use learning_skills_core::{Block, BlockId, BlockKind};
    use learning_skills_net::HttpTransport;
    use learning_skills_store::{read_library, save_changes_in, write_meta_in};
    let m = mac("phones");
    let lib_id = log::library_id(&open_at(&m.dir.join("library.db")).unwrap());
    let phone = |name: &str| {
        let d = scratch(name);
        let c = open_at(&d.join("library.db")).unwrap();
        write_meta_in(&c, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&c, Some(&lib_id)).unwrap();
        (d, c)
    };
    let (d1, p1) = phone("p1");
    let (d2, p2) = phone("p2");
    let photo = png(7, 64);
    let name = assets::add(&p1, &photo, "png", Some("IMG_0042")).unwrap();
    let mut lib = read_library(&p1).unwrap();
    let id = lib.add_for_tests("SYNC TEST photo", None);
    let mut blocks = from_markdown("a photo:");
    blocks.push(Block::new(BlockId(77), BlockKind::Image { src: name.clone(), alt: None, width: None }));
    lib.get_mut(id).unwrap().blocks = blocks;
    lib.mark_dirty(id);
    save_changes_in(&p1, &mut lib, 5).unwrap();
    let t1 = HttpTransport::new(&m.addr, &m.token);
    let r = learning_skills_sync::sync_once(&p1, &t1).unwrap();
    assert_eq!(r.files.pushed, 1, "{:?}", r.files);
    assert_eq!(std::fs::read(m.dir.join("assets").join(&name)).unwrap(), photo);
    let token2 = pair(&m.addr, &m.server.new_code(), "p2", "Phone 2").unwrap().token;
    let r = learning_skills_sync::sync_once(&p2, &HttpTransport::new(&m.addr, &token2)).unwrap();
    assert_eq!(r.files.ready, vec![name.clone()], "{:?}", r.files);
    assert_eq!(std::fs::read(d2.join("assets").join(&name)).unwrap(), photo);
    let _ = (d1, p2);
    drop(m.server);
}

const DRAWN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;

/// An uploaded SVG is measured by the helper before it's kept: a bad file
/// is `not_a_picture` as today, a helper that can't start a temporary
/// error, and nothing is written for either.
#[test]
fn an_uploaded_svg_is_measured_by_the_helper_before_its_kept() {
    let svg = FakeHelper::new(Helper::Bad);
    let m = mac_with("svg-put", svg.clone());
    let before = files(&m.dir.join("assets"));
    let sha = sha256_hex(DRAWN.as_bytes());
    let (st, _, body) = put_raw(&m, "d1.svg", DRAWN.as_bytes(), &sha);
    assert_eq!(st, 400);
    assert!(String::from_utf8_lossy(&body).contains("not_a_picture"));
    assert_eq!(svg.calls(), 1);
    svg.set(Helper::Gone);
    let (st, h, body) = put_raw(&m, "d1.svg", DRAWN.as_bytes(), &sha);
    assert_eq!(st, 503, "{}", String::from_utf8_lossy(&body));
    assert!(header(&h, "retry-after").is_some(), "the device tries again");
    assert_eq!(files(&m.dir.join("assets")), before, "nothing written");
    svg.set(Helper::Works);
    assert_eq!(put(&m, "d1.svg", DRAWN.as_bytes(), &sha), 200);
    assert_eq!(std::fs::read(m.dir.join("assets/d1.svg")).unwrap(), DRAWN.as_bytes());
    // Broken XML: refused, by the helper (the app itself never reads
    // an SVG; a check without usvg comes before it in 2c's last step).
    assert_eq!(put(&m, "d2.svg", b"<svg", &sha256_hex(b"<svg")), 400);
    // A PNG never goes to the helper.
    let calls = svg.calls();
    let p = png(4, 30);
    assert_eq!(put(&m, "p.png", &p, &sha256_hex(&p)), 200);
    assert_eq!(svg.calls(), calls);
    drop(m.server);
}

/// `?as=png` of an SVG is drawn by the helper: a bad file is unreadable
/// as today, a helper that can't start a temporary error.
#[test]
fn as_png_of_an_svg_is_drawn_by_the_helper() {
    let svg = FakeHelper::new(Helper::Works);
    let m = mac_with("svg-as-png", svg.clone());
    assert_eq!(get(&m, "/v1/assets/drawing.svg?as=png&w=100").0, 200);
    assert_eq!(svg.calls(), 1);
    svg.set(Helper::Bad);
    assert_eq!(get(&m, "/v1/assets/drawing.svg?as=png&w=100").0, 422);
    svg.set(Helper::Gone);
    let (st, h, _) = get(&m, "/v1/assets/drawing.svg?as=png&w=100");
    assert_eq!(st, 503);
    assert!(header(&h, "retry-after").is_some());
    drop(m.server);
}

/// A slow SVG holds up no other request.
#[test]
fn a_slow_svg_holds_up_nothing_else() {
    let m = mac_with("svg-slow", FakeHelper::new(Helper::Slow));
    let (addr, token) = (m.addr.clone(), m.token.clone());
    let slow = std::thread::spawn(move || {
        let sha = sha256_hex(DRAWN.as_bytes());
        let h = vec![("Authorization", format!("Bearer {token}")), ("X-Sha256", sha)];
        raw(&addr, "PUT", b"/v1/assets/slow.svg", &h, DRAWN.as_bytes()).0
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    let t = std::time::Instant::now();
    assert_eq!(get(&m, "/v1/assets/aa11-shot.png").0, 200);
    assert_eq!(get(&m, "/v1/assets?since=0").0, 200);
    assert!(t.elapsed() < std::time::Duration::from_millis(700), "{:?}", t.elapsed());
    assert_eq!(slow.join().unwrap(), 200);
    drop(m.server);
}

/// Nothing is lost: with the helper gone, a phone's SVG isn't taken (a
/// temporary error) but its note syncs; once the helper works, the next
/// round brings the picture, and the other phone gets both.
#[test]
fn an_svg_refused_while_the_helper_is_gone_arrives_on_the_next_round() {
    use learning_skills_core::format::markdown::from_markdown;
    use learning_skills_core::{Block, BlockId, BlockKind};
    use learning_skills_net::HttpTransport;
    use learning_skills_store::{read_library, save_changes_in, write_meta_in};
    let svg = FakeHelper::new(Helper::Gone);
    let m = mac_with("svg-gone", svg.clone());
    let lib_id = log::library_id(&open_at(&m.dir.join("library.db")).unwrap());
    let phone = |name: &str| {
        let d = scratch(name);
        let c = open_at(&d.join("library.db")).unwrap();
        write_meta_in(&c, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&c, Some(&lib_id)).unwrap();
        (d, c)
    };
    let (d1, p1) = phone("svg-p1");
    let (d2, p2) = phone("svg-p2");
    let name = assets::add(&p1, DRAWN.as_bytes(), "svg", Some("drawing")).unwrap();
    let mut lib = read_library(&p1).unwrap();
    let id = lib.add_for_tests("SYNC TEST drawing", None);
    let mut blocks = from_markdown("a drawing:");
    blocks.push(Block::new(BlockId(78), BlockKind::Image { src: name.clone(), alt: None, width: None }));
    lib.get_mut(id).unwrap().blocks = blocks;
    lib.mark_dirty(id);
    save_changes_in(&p1, &mut lib, 5).unwrap();
    let t1 = HttpTransport::new(&m.addr, &m.token);
    let r = learning_skills_sync::sync_once(&p1, &t1).unwrap();
    assert_eq!(r.files.pushed, 0, "{:?}", r.files);
    assert!(r.files.failed.is_empty(), "not shown as a bad picture: {:?}", r.files);
    assert!(matches!(r.files.stopped, Some(learning_skills_sync::TransportError::RetryLater(_))), "{:?}", r.files);
    assert!(r.pushed > 0, "the note goes anyway");
    assert!(!m.dir.join("assets").join(&name).exists());
    svg.set(Helper::Works);
    let r = learning_skills_sync::sync_once(&p1, &t1).unwrap();
    assert_eq!(r.files.pushed, 1, "{:?}", r.files);
    assert_eq!(std::fs::read(m.dir.join("assets").join(&name)).unwrap(), DRAWN.as_bytes());
    let token2 = pair(&m.addr, &m.server.new_code(), "svg-p2", "Phone 2").unwrap().token;
    let r = learning_skills_sync::sync_once(&p2, &HttpTransport::new(&m.addr, &token2)).unwrap();
    assert_eq!(r.files.ready, vec![name.clone()], "{:?}", r.files);
    let lib2 = read_library(&p2).unwrap();
    assert!(lib2.roots().iter().any(|&id| lib2.get(id).is_some_and(|d| d.title.text == "SYNC TEST drawing")), "the note came too");
    let _ = d1;
    let _ = std::fs::remove_dir_all(&d2);
    drop(m.server);
}

/// Two uploads of one name with other bytes, answered by the helper at
/// the same moment: one is kept, the other is a conflict, and the file
/// is never replaced.
#[test]
fn two_svgs_uploaded_at_once_under_one_name_never_replace_each_other() {
    let m = mac_with("svg-race", FakeHelper::new(Helper::Together));
    for round in 0..12 {
        let name = format!("race{round}.svg");
        let bodies = [
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="{}" height="10"/></svg>"#, 10 + round),
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><circle r="{}"/></svg>"#, 3 + round),
        ];
        let sent: Vec<_> = bodies
            .iter()
            .map(|b| {
                let (addr, token, name, b) = (m.addr.clone(), m.token.clone(), name.clone(), b.clone());
                std::thread::spawn(move || {
                    let h = vec![("Authorization", format!("Bearer {token}")), ("X-Sha256", sha256_hex(b.as_bytes()))];
                    raw(&addr, "PUT", format!("/v1/assets/{name}").as_bytes(), &h, b.as_bytes()).0
                })
            })
            .collect();
        let st: Vec<u16> = sent.into_iter().map(|t| t.join().unwrap()).collect();
        let mut sorted = st.clone();
        sorted.sort();
        assert_eq!(sorted, [200, 409], "round {round}: {st:?}");
        let kept = std::fs::read_to_string(m.dir.join("assets").join(&name)).unwrap();
        let won = if st[0] == 200 { &bodies[0] } else { &bodies[1] };
        assert_eq!(&kept, won, "round {round}: the file is the one taken");
    }
    drop(m.server);
}

/// An SVG job that panics gives its place back: after more panics than
/// there are places, an SVG is still taken (not "try later" for good).
#[test]
fn an_svg_job_that_panics_gives_its_place_back() {
    let svg = FakeHelper::new(Helper::Panics);
    let m = mac_with("svg-panic", svg.clone());
    let sha = sha256_hex(DRAWN.as_bytes());
    for i in 0..6 {
        // No answer comes (the job panicked): the connection just closes.
        let mut c = TcpStream::connect(&m.addr).unwrap();
        let head = format!("PUT /v1/assets/p{i}.svg HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\nX-Sha256: {sha}\r\nContent-Length: {}\r\n\r\n", m.token, DRAWN.len());
        c.write_all(head.as_bytes()).unwrap();
        c.write_all(DRAWN.as_bytes()).unwrap();
        let _ = c.read_to_end(&mut Vec::new());
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    svg.set(Helper::Works);
    assert_eq!(put(&m, "after.svg", DRAWN.as_bytes(), &sha), 200);
    drop(m.server);
}

/// Several devices put different pictures under one name at the same
/// moment: exactly one is kept, the others hear 409, and the file is the
/// one that heard 200. (The hub serves requests side by side.)
#[test]
fn uploads_of_one_name_at_once_keep_exactly_one() {
    let m = mac("race");
    let (addr, token) = (m.addr.clone(), m.token.clone());
    for round in 0..20 {
        let name = format!("race-{round}.png");
        let go = std::sync::Arc::new(std::sync::Barrier::new(6));
        let tries: Vec<_> = (0..6u8)
            .map(|i| {
                let (addr, token, name, go) = (addr.clone(), token.clone(), name.clone(), go.clone());
                std::thread::spawn(move || {
                    let bytes = png(10 + i, 400);
                    let sha = learning_skills_store::assets::sha256_hex(&bytes);
                    let h = vec![("Authorization", format!("Bearer {token}")), ("X-Sha256", sha.clone())];
                    go.wait();
                    (raw(&addr, "PUT", format!("/v1/assets/{name}").as_bytes(), &h, &bytes).0, sha)
                })
            })
            .collect();
        let got: Vec<(u16, String)> = tries.into_iter().map(|t| t.join().unwrap()).collect();
        let kept: Vec<&String> = got.iter().filter(|(st, _)| *st == 200).map(|(_, sha)| sha).collect();
        assert_eq!(kept.len(), 1, "round {round}: {:?}", got.iter().map(|g| g.0).collect::<Vec<_>>());
        assert!(got.iter().all(|(st, _)| *st == 200 || *st == 409), "round {round}: {got:?}");
        let on_disk = learning_skills_store::assets::sha256_hex(&std::fs::read(m.dir.join("assets").join(&name)).unwrap());
        assert_eq!(&on_disk, kept[0], "round {round}: the file is the one kept");
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// A real recording (`crates/store/src/testdata/tiny.m4a`), `pad` bytes
/// longer: a `free` box after its `mdat`.
fn recording(n: u8, pad: usize) -> Vec<u8> {
    let mut b = include_bytes!("../../store/src/testdata/tiny.m4a").to_vec();
    b.extend_from_slice(&((pad + 9) as u32).to_be_bytes());
    b.extend_from_slice(b"free");
    b.push(n);
    b.resize(b.len() + pad, 0);
    b
}

/// The hub takes recordings (the owner, 2026-12-22): its hello says so,
/// they're kept in `audio/` beside `assets/`, and come down as they went
/// up, a long one (over a picture's limit) included.
#[test]
fn a_recording_goes_up_into_audio_and_comes_down() {
    use learning_skills_net::HttpTransport;
    use learning_skills_sync::Transport;
    let m = mac("recording");
    let (st, _, body) = get(&m, "/v1/hello");
    let hello: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((st, &hello["recordings"]), (200, &serde_json::json!(1)), "{hello}");
    let t = HttpTransport::new(&m.addr, &m.token);
    assert_eq!(t.takes_recordings(), Ok(true));
    let bytes = recording(1, 0);
    assert_eq!(put(&m, "c0ffee.m4a", &bytes, &sha256_hex(&bytes)), 200);
    assert_eq!(std::fs::read(m.dir.join("audio/c0ffee.m4a")).unwrap(), bytes);
    assert!(!m.dir.join("assets/c0ffee.m4a").exists());
    let conn = open_at(&m.dir.join("library.db")).unwrap();
    let row = assets::get(&conn, "c0ffee.m4a").unwrap().unwrap();
    assert_eq!((row.have, row.sha256.as_deref()), (true, Some(sha256_hex(&bytes).as_str())));
    let (st, h, body) = get(&m, "/v1/assets/c0ffee.m4a");
    assert_eq!((st, header(&h, "content-type")), (200, Some("audio/mp4")));
    assert_eq!(body, bytes);
    // Over a picture's 20 MiB: up and down whole, through the client.
    let long = recording(2, assets::MAX_BYTES as usize);
    t.put_asset("long.m4a", &long, &sha256_hex(&long)).unwrap();
    let back = t.get_asset("long.m4a", None).unwrap().unwrap();
    assert_eq!((back.bytes.len(), back.sha256), (long.len(), sha256_hex(&long)));
    // The same name, other bytes: a conflict, the file untouched.
    let other = recording(3, 0);
    assert_eq!(put(&m, "c0ffee.m4a", &other, &sha256_hex(&other)), 409);
    drop(m.server);
}

/// Not a recording though named one, over the recordings' cap, or a name
/// that would leave `audio/`: refused, and nothing written.
#[test]
fn a_bad_recording_is_refused() {
    let m = mac("bad-recording");
    let (st, _, body) = put_raw(&m, "x1.m4a", &png(4, 30), &sha256_hex(&png(4, 30)));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((st, v["error"].as_str()), (400, Some("not_a_picture")), "{v}");
    assert!(v["message"].as_str().unwrap().contains("recording"), "{v}");
    // Over 200 MiB, said by its length: refused before it's read.
    let mut s = TcpStream::connect(&m.addr).unwrap();
    let head = format!(
        "PUT /v1/assets/x2.m4a HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\nX-Sha256: 00\r\nContent-Length: {}\r\n\r\n",
        m.token,
        assets::MAX_RECORDING_BYTES + 1
    );
    s.write_all(head.as_bytes()).unwrap();
    // Its answer's first line, as soon as it comes (the hub then waits
    // for a body that never comes, so not to the end).
    s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    while !out.windows(2).any(|w| w == b"\r\n") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "closed before an answer");
        out.extend_from_slice(&buf[..n]);
    }
    assert!(out.starts_with(b"HTTP/1.1 413"), "{}", String::from_utf8_lossy(&out));
    drop(s);
    let ok = recording(5, 0);
    for name in ["x%2Fa.m4a", "..%2Fa.m4a", ".a.m4a", "a.mp3"] {
        let st = put(&m, name, &ok, &sha256_hex(&ok));
        assert!(st == 400 || st == 404, "{name}: {st}");
    }
    assert_eq!(std::fs::read_dir(m.dir.join("audio")).map_or(0, |d| d.count()), 0);
    drop(m.server);
}

/// This process's resident memory, sampled every 20 ms until dropped:
/// the most seen (an RSS sample, not every byte).
struct Peak {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    seen: std::thread::JoinHandle<u64>,
}

fn rss_kb() -> u64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

impl Peak {
    fn start() -> Peak {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s = stop.clone();
        let seen = std::thread::spawn(move || {
            let mut top = 0;
            while !s.load(std::sync::atomic::Ordering::SeqCst) {
                top = top.max(rss_kb());
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            top
        });
        Peak { stop, seen }
    }
    fn mb(self) -> u64 {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.seen.join().unwrap() / 1024
    }
}

/// A recording of the most a recording may be (200 MiB): through the hub
/// to its file and back, the hub's memory never near its size. The test
/// itself sends and reads it a MiB at a time.
#[test]
fn a_long_recording_is_streamed_through_the_hub_not_held() {
    use sha2::{Digest, Sha256};
    let m = mac("stream");
    let tiny = include_bytes!("../../store/src/testdata/tiny.m4a");
    let pad = assets::MAX_RECORDING_BYTES as usize - tiny.len() - 8;
    let chunk = vec![0u8; 1 << 20];
    let mut free = ((pad + 8) as u32).to_be_bytes().to_vec();
    free.extend_from_slice(b"free");
    let body = |each: &mut dyn FnMut(&[u8])| {
        each(tiny);
        each(&free);
        let mut left = pad;
        while left > 0 {
            let n = left.min(chunk.len());
            each(&chunk[..n]);
            left -= n;
        }
    };
    let mut h = Sha256::new();
    body(&mut |b| h.update(b));
    let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let total = assets::MAX_RECORDING_BYTES;
    let base = rss_kb() / 1024;
    let peak = Peak::start();
    let mut s = TcpStream::connect(&m.addr).unwrap();
    s.write_all(format!("PUT /v1/assets/long.m4a HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nX-Sha256: {sha}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n", m.token).as_bytes()).unwrap();
    body(&mut |b| s.write_all(b).unwrap());
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!(std::fs::metadata(m.dir.join("audio/long.m4a")).unwrap().len(), total);
    // Down again, read a MiB at a time and hashed as it comes (its body
    // by its length, or chunk by chunk).
    let mut s = TcpStream::connect(&m.addr).unwrap();
    s.write_all(format!("GET /v1/assets/long.m4a HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n", m.token).as_bytes()).unwrap();
    let mut buf = vec![0u8; 1 << 20];
    let mut head = Vec::new();
    let mut body = Body::default();
    loop {
        let n = s.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        if body.chunked.is_none() {
            head.extend_from_slice(&buf[..n]);
            let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let rest = head.split_off(end + 4);
            body.chunked = Some(String::from_utf8_lossy(&head).to_ascii_lowercase().contains("transfer-encoding: chunked"));
            body.feed(&rest);
            continue;
        }
        body.feed(&buf[..n]);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    assert!(head.starts_with("HTTP/1.1 200") && head.to_ascii_lowercase().contains(&format!("x-sha256: {sha}")), "{head}");
    let back: String = body.hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!((body.got, back), (total, sha));
    let peak = peak.mb();
    std::fs::remove_file(m.dir.join("audio/long.m4a")).unwrap();
    eprintln!("200 MiB through the hub: {base} MB before, {peak} MB at the most");
    assert!(peak < base + 64, "200 MiB through the hub: {base} MB before, {peak} MB at the most");
    drop(m.server);
}

/// A response body as it comes: hashed, by its length or its chunks.
#[derive(Default)]
struct Body {
    chunked: Option<bool>,
    /// Of a chunk: its size line so far, or what's left of its data (and
    /// its CRLF).
    line: Vec<u8>,
    left: usize,
    hash: sha2::Sha256,
    got: u64,
}

impl Body {
    fn feed(&mut self, mut data: &[u8]) {
        use sha2::Digest;
        if self.chunked != Some(true) {
            self.hash.update(data);
            self.got += data.len() as u64;
            return;
        }
        while !data.is_empty() {
            if self.left > 0 {
                let n = self.left.min(data.len());
                // The data, then its CRLF (the last two of `left`).
                let data_part = n.min(self.left.saturating_sub(2));
                self.hash.update(&data[..data_part]);
                self.got += data_part as u64;
                self.left -= n;
                data = &data[n..];
                continue;
            }
            let b = data[0];
            data = &data[1..];
            self.line.push(b);
            if self.line.ends_with(b"\r\n") {
                let size = usize::from_str_radix(String::from_utf8_lossy(&self.line[..self.line.len() - 2]).trim(), 16).unwrap_or(0);
                self.line.clear();
                self.left = if size == 0 { 0 } else { size + 2 };
            }
        }
    }
}

/// An upload cut off by a crash leaves its hidden file (up to 200 MiB):
/// the hub removes those over an hour old when it starts, in `audio/`
/// and `assets/`, and leaves a fresh one (an upload of another hub's
/// moment) and anything else.
#[test]
fn old_cut_off_uploads_are_removed_when_the_hub_starts() {
    let dir = scratch("sweep");
    for d in ["audio", "assets"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        let old = std::fs::File::create(dir.join(d).join(".upload-old")).unwrap();
        old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600)).unwrap();
        std::fs::write(dir.join(d).join(".upload-fresh"), b"x").unwrap();
        let other = std::fs::File::create(dir.join(d).join(".kept")).unwrap();
        other.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600)).unwrap();
    }
    let db = dir.join("library.db");
    let conn = open_at(&db).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(db, "Test Mac", "hub-sweep", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    for d in ["audio", "assets"] {
        let mut left: Vec<String> = std::fs::read_dir(dir.join(d)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, [".kept", ".upload-fresh"], "{d}");
    }
    drop(server);
}

/// A recording of `total` bytes written to `path` a MiB at a time (the
/// real tiny one, then a `free` box of zeros): its hash.
fn write_long_recording(path: &Path, total: usize) -> String {
    use sha2::{Digest, Sha256};
    let tiny = include_bytes!("../../store/src/testdata/tiny.m4a");
    let pad = total - tiny.len() - 8;
    let mut f = std::fs::File::create(path).unwrap();
    let mut h = Sha256::new();
    let mut put = |b: &[u8]| {
        f.write_all(b).unwrap();
        h.update(b);
    };
    put(tiny);
    let mut free = ((pad + 8) as u32).to_be_bytes().to_vec();
    free.extend_from_slice(b"free");
    put(&free);
    let chunk = vec![0u8; 1 << 20];
    let mut left = pad;
    while left > 0 {
        let n = left.min(chunk.len());
        put(&chunk[..n]);
        left -= n;
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A 200 MiB recording from one phone to the other through the hub, by
/// the files' sync over HTTP: no side holds it whole (the hub, both phones
/// and their stores all run in this process, sampled together).
#[test]
fn a_long_recording_goes_phone_to_phone_without_being_held() {
    use learning_skills_core::format::markdown::from_markdown;
    use learning_skills_core::{Block, BlockId, BlockKind};
    use learning_skills_net::HttpTransport;
    use learning_skills_store::{read_library, save_changes_in, write_meta_in};
    use learning_skills_sync::{FileOptions, Transport, sync_files};
    let m = mac("phones-long");
    let lib_id = log::library_id(&open_at(&m.dir.join("library.db")).unwrap());
    let phone = |name: &str| {
        let d = scratch(name);
        let c = open_at(&d.join("library.db")).unwrap();
        write_meta_in(&c, log::META_DEVICE_NAME, name).unwrap();
        log::enable_sync(&c, Some(&lib_id)).unwrap();
        (d, c)
    };
    let (d1, p1) = phone("long1");
    let (d2, p2) = phone("long2");
    std::fs::create_dir_all(d1.join("audio")).unwrap();
    let sha = write_long_recording(&d1.join("audio/long.m4a"), assets::MAX_RECORDING_BYTES as usize);
    let base = rss_kb() / 1024;
    let peak = Peak::start();
    assets::record_added(&p1, "long.m4a").unwrap();
    let mut lib = read_library(&p1).unwrap();
    let id = lib.add_for_tests("SYNC TEST long recording", None);
    let mut blocks = from_markdown("the lecture:");
    blocks.push(Block::new(BlockId(78), BlockKind::Audio { src: "long.m4a".into(), duration_s: 3600. }));
    lib.get_mut(id).unwrap().blocks = blocks;
    lib.mark_dirty(id);
    save_changes_in(&p1, &mut lib, 5).unwrap();
    let t1 = HttpTransport::new(&m.addr, &m.token);
    learning_skills_sync::sync_once(&p1, &t1).unwrap();
    let o = FileOptions { recordings: t1.takes_recordings().unwrap(), ..FileOptions::default() };
    let r = sync_files(&p1, &t1, &o).unwrap();
    assert_eq!(r.uploaded, ["long.m4a"], "{r:?}");
    let token2 = pair(&m.addr, &m.server.new_code(), "long2", "Phone 2").unwrap().token;
    let t2 = HttpTransport::new(&m.addr, &token2);
    learning_skills_sync::sync_once(&p2, &t2).unwrap();
    let r = sync_files(&p2, &t2, &o).unwrap();
    assert_eq!(r.ready, ["long.m4a"], "{r:?}");
    let peak = peak.mb();
    let (got, _) = assets::sha256_file(&d2.join("audio/long.m4a")).unwrap();
    assert_eq!(got, sha);
    for d in [&d1, &d2, &m.dir] {
        let _ = std::fs::remove_file(d.join("audio/long.m4a"));
    }
    eprintln!("200 MiB phone to phone: {base} MB before, {peak} MB at the most");
    assert!(peak < base + 64, "200 MiB phone to phone: {base} MB before, {peak} MB at the most");
    drop(m.server);
}

/// A real RGB PNG of `w` × `h` black pixels: some 150 KB for 7000 ×
/// 7000, which decodes to 147 MB.
fn black_png(w: u32, h: u32) -> Vec<u8> {
    use std::io::Write as _;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let ihdr = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    chunk(&mut out, b"IHDR", &ihdr);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = vec![0u8; 1 + 3 * w as usize];
    for _ in 0..h {
        z.write_all(&row).unwrap();
    }
    chunk(&mut out, b"IDAT", &z.finish().unwrap());
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A small file that says it's a 49-megapixel picture: its PNG is
/// refused (422) before it's decoded, and the hub goes on.
#[test]
fn as_png_of_a_picture_past_40_megapixels_is_refused() {
    let m = mac("as-png-huge");
    let bomb = black_png(7000, 7000);
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    assert_eq!(put(&m, "bomb.png", &bomb, &sha256_hex(&bomb)), 200);
    let (st, _, body) = get(&m, "/v1/assets/bomb.png?as=png&w=100");
    let body = String::from_utf8_lossy(&body);
    assert_eq!(st, 422, "{body}");
    assert!(body.contains("too large to draw"), "{body}");
    assert_eq!(get(&m, "/v1/assets/aa11-shot.png?as=png&w=20").0, 200);
    drop(m.server);
}

/// Every file the hub answers with says it's only what its type says
/// (`nosniff`) and may run nothing if opened in a browser (`sandbox`):
/// a stored SVG goes out as it came, scripts and all, since the check
/// refuses none of them (drawing runs none).
#[test]
fn every_file_answer_says_nosniff_and_sandbox() {
    let m = mac("file-headers");
    let bytes = recording(7, 0);
    assert_eq!(put(&m, "f00d.m4a", &bytes, &sha256_hex(&bytes)), 200);
    for target in ["/v1/assets/drawing.svg", "/v1/assets/aa11-shot.png", "/v1/assets/drawing.svg?as=png&w=40", "/v1/assets/aa11-shot.png?as=png&w=20", "/v1/assets/f00d.m4a"] {
        let (st, h, _) = get(&m, target);
        assert_eq!(st, 200, "{target}");
        assert_eq!(header(&h, "x-content-type-options"), Some("nosniff"), "{target}");
        assert_eq!(header(&h, "content-security-policy"), Some("sandbox"), "{target}");
    }
    drop(m.server);
}
