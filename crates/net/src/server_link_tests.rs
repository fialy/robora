//! Pairing by link (hub-tls.md §2), the hub's side and the client's,
//! against a real hub on 127.0.0.1 with a key file in a temporary folder.

use super::*;
use crate::{HttpTransport, LinkError, PairLink, TlsOptions, pair_with_link};
use learning_skills_sync::{Transport, TransportError};

const HUB_ID: &str = "01939a7e-5c2b-7f00-8a1d-3c4e5f607182";

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-link-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn hub_in(dir: &Path, key: &str, tls: bool) -> HubServer {
    let path = dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", HUB_ID, &learning_skills_store::log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    if tls {
        o.tls = Some(TlsOptions::new(dir.join(key)));
    }
    HubServer::start(o).unwrap()
}

fn hub(name: &str) -> HubServer {
    hub_in(&scratch(name), "hub-key.der", true)
}

fn now() -> u64 {
    learning_skills_store::now() as u64
}

fn link_of(server: &HubServer) -> PairLink {
    let (text, left) = server.new_pair_link("127.0.0.1").unwrap();
    assert!(left > 290 && left <= 300, "{left}");
    PairLink::parse(&text, now()).unwrap()
}

#[test]
fn a_good_link_gives_a_token_that_syncs_pinned_and_works_once() {
    let server = hub("good");
    let link = link_of(&server);
    assert_eq!((link.hub_id.as_str(), link.name.as_str(), link.port, link.pin), (HUB_ID, "Test Mac", server.tls_port.unwrap(), server.pin.unwrap()));
    let p = pair_with_link(&link, "phone-1", "Phone").unwrap();
    assert_eq!(p.hub_id, HUB_ID);
    assert_eq!(server.devices().len(), 1);
    assert_eq!(server.pair_link_left(), None, "the QR code goes from the screen");
    let t = HttpTransport::pinned(&format!("127.0.0.1:{}", link.port), &p.token, &link.pin);
    assert!(t.pull(None, 10).is_ok(), "the token works over TLS");
    // The same link again (a screenshot of it): refused.
    assert_eq!(pair_with_link(&link, "phone-2", "Other"), Err(TransportError::Unauthorized));
    assert_eq!(server.devices().len(), 1);
}

#[test]
fn five_wrong_secrets_end_the_link() {
    let server = hub("tries");
    let link = link_of(&server);
    let mut wrong = link.clone();
    wrong.secret[0] ^= 1;
    for _ in 0..5 {
        assert_eq!(pair_with_link(&wrong, "guesser", "Guesser"), Err(TransportError::Unauthorized));
    }
    assert_eq!(server.pair_link_left(), None);
    assert_eq!(pair_with_link(&link, "phone", "Phone"), Err(TransportError::Unauthorized), "even the right one, after 5 wrong");
    assert!(server.devices().is_empty());
}

#[test]
fn an_expired_link_is_refused_by_the_mac_and_a_screenshot_is_useless() {
    let server = hub("expired");
    let link = link_of(&server);
    server.age_link_by(Duration::from_secs(5 * 60));
    assert_eq!(server.pair_link_left(), None);
    assert_eq!(pair_with_link(&link, "phone", "Phone"), Err(TransportError::Unauthorized));
    // The device says so by itself once its clock is past it (and the slack).
    assert_eq!(PairLink::parse(&link.to_link(), link.expires + 61), Err(LinkError::Expired));
}

#[test]
fn a_cancelled_or_replaced_link_is_refused() {
    let server = hub("cancel");
    let old = link_of(&server);
    let new = link_of(&server);
    assert_eq!(pair_with_link(&old, "phone", "Phone"), Err(TransportError::Unauthorized), "replaced");
    server.cancel_pairing();
    assert_eq!(server.pair_link_left(), None);
    assert_eq!(pair_with_link(&new, "phone", "Phone"), Err(TransportError::Unauthorized), "cancelled");
}

#[test]
fn the_link_is_never_answered_over_plain_http() {
    let server = hub("plain");
    let link = link_of(&server);
    let secret = crate::pairlink::secret_text(&link.secret);
    let r = ureq::post(&format!("http://127.0.0.1:{}/v1/pair/link", server.port))
        .set(PROTOCOL_HEADER, "1")
        .send_json(json!({ "secret": secret, "device_id": "x", "device_name": "x" }));
    assert!(matches!(r, Err(ureq::Error::Status(403, _))), "{r:?}");
    assert!(server.devices().is_empty());
    // Not used up by that: it still works over TLS.
    assert!(pair_with_link(&link, "phone", "Phone").is_ok());
}

#[test]
fn another_key_at_the_address_gets_nothing_and_the_link_still_works() {
    let real = hub("real");
    let link = link_of(&real);
    // Someone else on the Wi-Fi, answering at the address in the link.
    let imitator = hub("imitator");
    assert_ne!(imitator.pin, real.pin);
    let mut redirected = link.clone();
    redirected.port = imitator.tls_port.unwrap();
    let e = pair_with_link(&redirected, "phone", "Phone").unwrap_err();
    assert_eq!(e, TransportError::Permanent(crate::tls::IDENTITY_CHANGED.into()));
    assert!(imitator.devices().is_empty() && real.devices().is_empty());
    // The secret never left: the real Mac's link is unused.
    assert!(real.pair_link_left().is_some());
    assert!(pair_with_link(&link, "phone", "Phone").is_ok());
}

#[test]
fn an_answer_from_another_hub_with_the_same_key_is_refused() {
    // Two hubs sharing a key file (a copied folder): the pin matches, but
    // the answer names another hub than the code does.
    let dir = scratch("samekey");
    let a = hub_in(&dir, "hub-key.der", true);
    let other_dir = scratch("samekey-b");
    std::fs::copy(dir.join("hub-key.der"), other_dir.join("hub-key.der")).unwrap();
    let path = other_dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Other Mac", "11111111-2222-7333-8444-555555555555", &learning_skills_store::log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.tls = Some(TlsOptions::new(other_dir.join("hub-key.der")));
    let b = HubServer::start(o).unwrap();
    assert_eq!(a.pin, b.pin);
    let mut link = link_of(&b);
    link.hub_id = HUB_ID.into();
    let e = pair_with_link(&link, "phone", "Phone").unwrap_err();
    assert!(matches!(&e, TransportError::Permanent(m) if m.contains("isn't from the Mac")), "{e:?}");
}

/// The address the server behind the fronts listens on, for every hub
/// bind (every interface included): this machine's, in the same family.
/// No socket, so a normal run asks nothing of macOS's firewall.
#[test]
fn the_server_behind_the_front_is_on_loopback_for_any_bind() {
    for bind in ["0.0.0.0", "::", "192.168.1.20", "fe80::1", "127.0.0.1", "::1"] {
        let bind: IpAddr = bind.parse().unwrap();
        let up = crate::tls::loopback(bind);
        assert!(up.is_loopback() && up.is_ipv4() == bind.is_ipv4(), "{bind} -> {up}");
    }
    // And that's the address each one is started on.
    let src = include_str!("server.rs");
    let starts = src.matches("Server::http(").count();
    assert!(starts >= 2, "{starts}");
    assert_eq!(src.matches("Server::http(SocketAddr::new(crate::tls::loopback(o.bind), 0))").count(), starts);
}

/// The same with a real hub on every interface: only with LSA_LAN_TESTS=1,
/// since a test program listening there asks macOS's firewall (a dialog
/// on the owner's screen, for each new build).
#[test]
fn the_server_behind_the_front_listens_on_loopback_only() {
    if std::env::var("LSA_LAN_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set LSA_LAN_TESTS=1 to start a hub on every interface");
        return;
    }
    // Even with the hub on every interface, the server whose requests
    // count as TLS takes connections from this machine only.
    let dir = scratch("loopback");
    let path = dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", HUB_ID, &learning_skills_store::log::library_id(&conn));
    o.advertise = false;
    assert!(o.bind.is_unspecified());
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    let server = HubServer::start(o).unwrap();
    let (inner, _) = server.inner.as_ref().unwrap();
    let addr = inner.server_addr().to_ip().unwrap();
    assert!(addr.ip().is_loopback(), "{addr}");
}

#[test]
fn a_hub_without_tls_has_no_link() {
    let server = hub_in(&scratch("notls"), "unused", false);
    assert_eq!(server.new_pair_link("127.0.0.1"), None);
}

#[test]
fn bad_requests_to_the_link_endpoint_change_nothing() {
    let server = hub("bad");
    let link = link_of(&server);
    let secret = crate::pairlink::secret_text(&link.secret);
    let (tls, _) = crate::tls::pinned_config(link.pin);
    let agent = crate::client::agent_with(Some(&tls));
    let url = format!("https://127.0.0.1:{}/v1/pair/link", link.port);
    // The answer's status.
    let post = |body: Value| match agent.post(&url).set(PROTOCOL_HEADER, "1").send_json(body) {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(code, _)) => code,
        Err(e) => panic!("{e}"),
    };
    for body in [
        json!({ "secret": secret, "device_id": "", "device_name": "x" }),
        json!({ "secret": secret, "device_id": "x".repeat(65), "device_name": "x" }),
        json!({ "secret": secret, "device_id": "x", "device_name": "x".repeat(201) }),
        json!({ "secret": secret, "device_id": "x", "device_name": "Phone\u{202E}enohP" }),
        json!({ "secret": secret, "device_id": "x", "device_name": "Phone\u{7}" }),
        json!({ "secret": secret, "device_id": "x\u{200E}", "device_name": "x" }),
    ] {
        assert_eq!(post(body.clone()), 400, "{body}");
    }
    for s in [String::new(), "A".repeat(22), format!("{secret}A"), secret.to_uppercase()] {
        assert_eq!(post(json!({ "secret": s, "device_id": "x", "device_name": "x" })), 401);
    }
    assert!(server.devices().is_empty());
}

/// The log scan: a whole pairing in a child process, and everything it
/// printed searched for the secret.
#[test]
fn the_secret_is_never_logged() {
    let out = scratch("logscan").join("link.txt");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", "server::link_tests::log_scan_child", "--include-ignored", "--nocapture", "--test-threads=1"])
        .env("LSA_LOG_SCAN_OUT", &out)
        .env("RUST_LOG", "trace");
    let (ok, printed) = output_within(child, Duration::from_secs(120)).unwrap_or_else(|e| panic!("{e}"));
    assert!(ok, "{printed}");
    assert!(printed.contains("1 passed"), "the child ran: {printed}");
    let link = PairLink::parse(&std::fs::read_to_string(&out).unwrap(), now()).unwrap();
    let secret = crate::pairlink::secret_text(&link.secret);
    assert!(!printed.contains(&secret), "the secret was printed:\n{printed}");
    let hex: String = link.secret.iter().map(|b| format!("{b:02x}")).collect();
    assert!(!printed.contains(&hex));
}

#[test]
#[ignore = "run by the_secret_is_never_logged, in a child process"]
fn log_scan_child() {
    let Some(out) = std::env::var_os("LSA_LOG_SCAN_OUT") else { return };
    let server = hub("logscan-child");
    let (text, _) = server.new_pair_link("127.0.0.1").unwrap();
    std::fs::write(out, &text).unwrap();
    let link = PairLink::parse(&text, now()).unwrap();
    // Every path: a wrong try, the right one, a reuse, and the debug form.
    let mut wrong = link.clone();
    wrong.secret[1] ^= 1;
    let _ = pair_with_link(&wrong, "phone", "Phone");
    pair_with_link(&link, "phone", "Phone").unwrap();
    let _ = pair_with_link(&link, "phone", "Phone");
    eprintln!("{link:?}");
    server.stop();
}

// The AI relay through the TLS front: the same routes and checks, and a
// long poll held through it for its whole wait.

struct OneTurn(Arc<crate::relay::TurnLog>);

impl crate::relay::AiRelay for OneTurn {
    fn provider(&self) -> Option<String> {
        Some("claude".into())
    }
    fn start(&self, _: &str, _: String, _: Option<String>, _: Option<crate::relay::PhoneLine>) -> Result<u64, crate::relay::StartError> {
        Ok(1)
    }
    fn stop(&self, _: &str, _: u64) -> Result<bool, crate::relay::MacBusy> {
        Ok(true)
    }
    fn answer(&self, _: &str, _: u64, _: bool) -> Result<bool, crate::relay::MacBusy> {
        Ok(false)
    }
    fn log(&self, _: &str, turn: u64) -> Option<Arc<crate::relay::TurnLog>> {
        (turn == 1).then(|| self.0.clone())
    }
    fn device_removed(&self, _: &str) {}
}

#[test]
fn a_long_poll_is_held_through_the_tls_front_for_its_whole_wait() {
    let dir = scratch("relay-tls");
    let path = dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    let log = crate::relay::TurnLog::new();
    let mut o = Options::new(path, "Test Mac", HUB_ID, &learning_skills_store::log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    o.ai = Some(Arc::new(OneTurn(log.clone())));
    o.poll_wait = Duration::from_millis(1500);
    let server = HubServer::start(o).unwrap();
    let token = crate::pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), "phone", "Phone").unwrap().token;
    let (tls, _) = crate::tls::pinned_config(server.pin.unwrap());
    let agent = crate::client::agent_with(Some(&tls));
    let base = format!("https://127.0.0.1:{}", server.tls_port.unwrap());
    let get = |path: &str, auth: bool| {
        let mut r = agent.get(&format!("{base}{path}")).set(PROTOCOL_HEADER, "1");
        if auth {
            r = r.set("Authorization", &format!("Bearer {token}"));
        }
        match r.call() {
            Ok(r) => (r.status(), r.into_json::<Value>().unwrap_or(Value::Null)),
            Err(ureq::Error::Status(c, r)) => (c, r.into_json::<Value>().unwrap_or(Value::Null)),
            Err(e) => panic!("{e}"),
        }
    };
    // The same checks as over HTTP: no token, no relay.
    assert_eq!(get("/v1/ai/turns/1/events?after=0", false).0, 401);
    // Held for the whole wait, then answered empty.
    let start = Instant::now();
    let (status, body) = get("/v1/ai/turns/1/events?after=0", true);
    assert_eq!((status, body), (200, json!({ "events": [], "done": false })));
    assert!(start.elapsed() >= Duration::from_millis(1400), "held its wait: {:?}", start.elapsed());
    // An event while it waits: passed through at once.
    let l = log.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        l.push(crate::relay::RelayEvent::Text("A tree".into()));
    });
    let start = Instant::now();
    let (_, body) = get("/v1/ai/turns/1/events?after=0", true);
    assert!(start.elapsed() < Duration::from_millis(1200), "{:?}", start.elapsed());
    assert_eq!(body["events"][0]["text"], "A tree");
    // hello's "ai" field comes through too.
    assert!(get("/v1/hello", false).1.get("ai").is_some());
}

/// A child process's success and everything it printed, or an error
/// once `limit` has passed: it's killed then, never waited for forever.
fn output_within(mut cmd: std::process::Command, limit: Duration) -> Result<(bool, String), String> {
    use std::io::Read;
    let mut child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = r {
                let _ = r.read_to_string(&mut s);
            }
            s
        })
    }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("still running after {limit:?}: killed"));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok((status.success(), format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default())))
}

#[test]
fn a_child_that_runs_on_is_killed_at_its_deadline() {
    let start = Instant::now();
    let mut sleeper = std::process::Command::new("/bin/sleep");
    sleeper.arg("30");
    let e = output_within(sleeper, Duration::from_millis(300)).unwrap_err();
    assert!(e.contains("killed"), "{e}");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    let mut echo = std::process::Command::new("/bin/echo");
    echo.arg("done");
    assert_eq!(output_within(echo, Duration::from_secs(10)).unwrap(), (true, "done\n".to_string()));
}

// The upgrade of a device paired over HTTP (hub-tls.md §5).

/// A device paired with the 6 digits over HTTP, as the owner's are today:
/// its id and token.
fn paired_over_http(server: &HubServer, device_id: &str) -> String {
    crate::pair(&format!("127.0.0.1:{}", server.port), &server.new_code(), device_id, "Phone").unwrap().token
}

fn pinned(server: &HubServer, token: &str) -> HttpTransport {
    HttpTransport::pinned(&format!("127.0.0.1:{}", server.tls_port.unwrap()), token, &server.pin.unwrap())
}

fn plain(server: &HubServer, token: &str) -> HttpTransport {
    HttpTransport::new(&format!("127.0.0.1:{}", server.port), token)
}

#[test]
fn hello_says_where_tls_is() {
    let server = hub("hello");
    let h = crate::hello(&format!("127.0.0.1:{}", server.port)).unwrap();
    assert_eq!(h.tls_port, server.tls_port);
    let plain_only = hub_in(&scratch("hello-plain"), "unused", false);
    assert_eq!(crate::hello(&format!("127.0.0.1:{}", plain_only.port)).unwrap().tls_port, None);
    assert_eq!(crate::upgrade("127.0.0.1", plain_only.port, "token", "phone"), Ok(None), "nothing to upgrade to yet");
}

#[test]
fn a_device_paired_over_http_upgrades_and_its_old_token_ends_at_the_new_ones_first_use() {
    let server = hub("upgrade");
    let old = paired_over_http(&server, "phone");
    let up = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap();
    assert_eq!((up.pin, up.tls_port), (server.pin.unwrap(), server.tls_port.unwrap()));
    assert_ne!(up.token, old);
    assert!(!format!("{up:?}").contains(&up.token), "the token isn't in its debug form");

    // Until the new token is used: the old one over TLS only, and the new
    // one never over plain HTTP (it isn't promoted that way either).
    assert!(pinned(&server, &old).pull(None, 1).is_ok());
    assert_eq!(plain(&server, &old).pull(None, 1).unwrap_err(), TransportError::Unauthorized, "not over plain HTTP any more");
    assert_eq!(plain(&server, &up.token).pull(None, 1).unwrap_err(), TransportError::Unauthorized, "the new token, before its first use");
    assert!(pinned(&server, &old).pull(None, 1).is_ok(), "that didn't end the rotation");
    // The new one's first use, over TLS, ends it.
    assert!(pinned(&server, &up.token).pull(None, 1).is_ok());
    assert_eq!(pinned(&server, &old).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
    // An upgraded device is TLS-only, whichever token.
    for t in [&up.token, &old] {
        assert_eq!(plain(&server, t).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
    }
    assert!(pinned(&server, &up.token).pull(None, 1).is_ok());
}

#[test]
fn a_device_paired_by_link_is_tls_only_and_one_never_upgraded_keeps_plain_http() {
    let server = hub("tls-only");
    let link = link_of(&server);
    let by_link = pair_with_link(&link, "phone-qr", "Phone").unwrap().token;
    assert_eq!(plain(&server, &by_link).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
    assert!(pinned(&server, &by_link).pull(None, 1).is_ok());
    // Until HTTP is switched off, a device not upgraded yet syncs as today.
    let old_style = paired_over_http(&server, "neovim");
    assert!(plain(&server, &old_style).pull(None, 1).is_ok());
    assert!(plain(&server, &old_style).pull(None, 1).is_ok(), "and again: nothing changed for it");
}

#[test]
fn a_lost_new_token_leaves_the_old_one_working_over_tls_and_rotating_again_is_clean() {
    let server = hub("lost");
    let old = paired_over_http(&server, "phone");
    // The app dies before it saves this one.
    let lost = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap().token;
    assert!(pinned(&server, &old).pull(None, 1).is_ok(), "it still syncs, over TLS");
    let again = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap().token;
    assert_ne!(again, lost);
    assert_eq!(pinned(&server, &lost).pull(None, 1).unwrap_err(), TransportError::Unauthorized, "the lost one never works");
    assert!(pinned(&server, &again).pull(None, 1).is_ok());
    assert_eq!(pinned(&server, &old).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
}

/// An HTTP "hub" answering hello with another TLS port (someone on the
/// Wi-Fi in the Mac's place): its port.
fn fake_hello(tls_port: u16) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten().take(4) {
            let mut buf = [0u8; 2048];
            let _ = std::io::Read::read(&mut c, &mut buf);
            let body = json!({ "hub_id": HUB_ID, "name": "Test Mac", "protocol": 1, "tls": { "port": tls_port } }).to_string();
            let _ = std::io::Write::write_all(&mut c, format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Protocol: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    port
}

#[test]
fn an_imitator_cant_prove_the_key_and_never_gets_the_token() {
    let real = hub("real-up");
    let token = paired_over_http(&real, "phone");
    // The imitator even has a device "phone" paired, with its own token.
    let imitator = hub("imitator-up");
    let theirs = paired_over_http(&imitator, "phone");
    let e = crate::upgrade("127.0.0.1", fake_hello(imitator.tls_port.unwrap()), &token, "phone").unwrap_err();
    assert_eq!(e, TransportError::Permanent(crate::client::PIN_UNCONFIRMED.into()));
    // The token was never sent: nothing rotated there, and the real one still works as before.
    let rotated: Option<String> = imitator.shared.db.lock().unwrap().query_row("SELECT next_token_hash FROM paired_devices", [], |r| r.get(0)).unwrap();
    assert_eq!(rotated, None);
    assert!(plain(&imitator, &theirs).pull(None, 1).is_ok());
    assert!(plain(&real, &token).pull(None, 1).is_ok());
    // An imitator with no such device: refused too.
    let stranger = hub("stranger-up");
    assert_eq!(crate::upgrade("127.0.0.1", fake_hello(stranger.tls_port.unwrap()), &token, "phone").unwrap_err(), TransportError::Unauthorized);
}

#[test]
fn the_upgrade_endpoints_are_tls_only_and_checked() {
    let server = hub("pin-checks");
    let token = paired_over_http(&server, "phone");
    let nonce = crate::pairlink::b64(&[7u8; 32]);
    let status = |r: Result<ureq::Response, ureq::Error>| match r {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(code, _)) => code,
        Err(e) => panic!("{e}"),
    };
    // Over plain HTTP: neither.
    let http = format!("http://127.0.0.1:{}", server.port);
    assert_eq!(status(ureq::post(&format!("{http}/v1/pin")).set(PROTOCOL_HEADER, "1").send_json(json!({ "device_id": "phone", "nonce": nonce }))), 403);
    assert_eq!(status(ureq::post(&format!("{http}/v1/token/rotate")).set(PROTOCOL_HEADER, "1").set("Authorization", &format!("Bearer {token}")).send_json(json!({}))), 403);
    // Over TLS: the fields checked, an unknown device refused, and a limit.
    let (tls, _) = crate::tls::pinned_config(server.pin.unwrap());
    let agent = crate::client::agent_with(Some(&tls));
    let url = format!("https://127.0.0.1:{}/v1/pin", server.tls_port.unwrap());
    let pin = |body: Value| status(agent.post(&url).set(PROTOCOL_HEADER, "1").send_json(body));
    assert_eq!(pin(json!({ "device_id": "", "nonce": nonce })), 400);
    assert_eq!(pin(json!({ "device_id": "x".repeat(65), "nonce": nonce })), 400);
    for bad in ["", "AAAA", &format!("{nonce}A"), &nonce.replace('H', "+")] {
        assert_eq!(pin(json!({ "device_id": "phone", "nonce": bad })), 400, "{bad}");
    }
    assert_eq!(pin(json!({ "device_id": "someone-else", "nonce": nonce })), 401);
    let codes: Vec<u16> = (0..40).map(|_| pin(json!({ "device_id": "phone", "nonce": nonce }))).collect();
    assert!(codes.contains(&429), "rate limited: {codes:?}");
    // Rotating needs the device's token.
    let rot = format!("https://127.0.0.1:{}/v1/token/rotate", server.tls_port.unwrap());
    assert_eq!(status(agent.post(&rot).set(PROTOCOL_HEADER, "1").set("Authorization", "Bearer nope").send_json(json!({}))), 401);
}

/// Anyone on the network may ask `/v1/pin` for made-up devices: each is
/// refused at once (401) and leaves nothing in the devices' rate table,
/// so it stays at its size however many ids come. Past 20 a minute from
/// one address, it's 429 (boundary audit gap 10), kept as one entry for
/// that address.
#[test]
fn pin_asks_for_unknown_devices_leave_the_rate_table_as_it_was() {
    let server = hub("pin-unknown");
    let _token = paired_over_http(&server, "phone");
    let (tls, _) = crate::tls::pinned_config(server.pin.unwrap());
    let agent = crate::client::agent_with(Some(&tls));
    let url = format!("https://127.0.0.1:{}/v1/pin", server.tls_port.unwrap());
    let nonce = crate::pairlink::b64(&[7u8; 32]);
    let before = server.shared.rate.lock().unwrap().len();
    for i in 0..2_000 {
        let r = agent.post(&url).set(PROTOCOL_HEADER, "1").send_json(json!({ "device_id": format!("{i:064}"), "nonce": nonce }));
        let want = if i < 20 { 401 } else { 429 };
        assert!(matches!(r, Err(ureq::Error::Status(s, _)) if s == want), "{i}: {r:?}");
    }
    assert_eq!(server.shared.rate.lock().unwrap().len(), before, "nothing kept for devices that don't exist");
    let pins: Vec<_> = server.shared.open.lock().unwrap().seen.keys().filter(|k| k.0 == Open::Pin).copied().collect();
    assert_eq!(pins, [(Open::Pin, Some(IpAddr::V4(Ipv4Addr::LOCALHOST)))], "one entry: this address's");
}

#[test]
fn the_proof_covers_the_key_the_nonce_and_the_device() {
    let key = [1u8; 32];
    let (pin, nonce) = (crate::Pin([2; 32]), [3u8; 32]);
    let p = crate::tls::pin_proof(&key, &pin, &nonce, "phone");
    assert_ne!(p, crate::tls::pin_proof(&[9; 32], &pin, &nonce, "phone"));
    assert_ne!(p, crate::tls::pin_proof(&key, &crate::Pin([4; 32]), &nonce, "phone"));
    assert_ne!(p, crate::tls::pin_proof(&key, &pin, &[5; 32], "phone"));
    assert_ne!(p, crate::tls::pin_proof(&key, &pin, &nonce, "phone2"));
}

/// What the Mac's Settings shows of its hub: where it listens and the
/// name it advertises (none while it doesn't).
#[test]
fn a_hub_says_where_it_listens_and_what_it_advertises() {
    let h = hub_in(&scratch("where"), "hub-key.der", false);
    assert_eq!(h.bound, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(h.host, None, "not advertised");
    assert_eq!(advertised_host(HUB_ID), "lskills-5f607182.local", "the id's last 8");
}

/// A storage error while rotating (here, the database refuses the new
/// token) is 500 "storage", "server error": never the database's own
/// words, which can name its files. The old token still works.
#[test]
fn a_rotate_that_cant_be_stored_is_500_without_its_own_words() {
    let dir = scratch("rotate-500");
    let server = hub_in(&dir, "hub-key.der", true);
    let token = paired_over_http(&server, "phone");
    let db = Connection::open(dir.join("library.db")).unwrap();
    db.execute_batch("CREATE TRIGGER no_rotate BEFORE UPDATE OF next_token_hash ON paired_devices BEGIN SELECT RAISE(ABORT, 'disk full at /Users/someone/library.db'); END").unwrap();
    let (tls, _) = crate::tls::pinned_config(server.pin.unwrap());
    let agent = crate::client::agent_with(Some(&tls));
    let rot = format!("https://127.0.0.1:{}/v1/token/rotate", server.tls_port.unwrap());
    let r = agent.post(&rot).set(PROTOCOL_HEADER, "1").set("Authorization", &format!("Bearer {token}")).send_json(json!({}));
    let Err(ureq::Error::Status(500, r)) = r else { panic!("{r:?}") };
    let text = r.into_string().unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((body["error"].as_str(), body["message"].as_str()), (Some("storage"), Some("server error")), "{text}");
    assert!(!text.contains("someone") && !text.contains("disk"), "{text}");
    assert!(pinned(&server, &token).pull(None, 1).is_ok(), "the old token still works");
}

/// A full disk while taking a picture, the file's or the record's, is said
/// in the hub's own words (`HUB_DISK_FULL`), as SQLite's is on the other
/// routes: the one 500 whose words go out, so devices can tell it.
#[test]
fn a_full_disk_while_taking_a_picture_is_said_as_the_hubs_full_disk() {
    let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
    assert_eq!(io_words(&full), learning_skills_sync::HUB_DISK_FULL);
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_ne!(io_words(&denied), learning_skills_sync::HUB_DISK_FULL);
    let sql_full = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL), None);
    assert_eq!(sql_words(&sql_full), learning_skills_sync::HUB_DISK_FULL);
    let sql_busy = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None);
    assert_ne!(sql_words(&sql_busy), learning_skills_sync::HUB_DISK_FULL);
    // And keep_asset answers with them.
    let src = include_str!("server.rs");
    let keep = &src[src.find("fn keep_asset(").unwrap()..];
    let keep = &keep[..keep.find("\n}\n").unwrap()];
    assert!(keep.contains("io_words(&e)") && keep.contains("sql_words(&e)") && !keep.contains("&e.to_string()"), "{keep}");
}

/// A picture or a token rotation refused by the full disk is kept for the
/// Mac's card, and a picture stored clears it, as a push does (tested
/// through a full hub in `server_poison_tests.rs`).
#[test]
fn uploads_and_rotations_tell_the_card_about_the_full_disk() {
    let src = include_str!("server.rs");
    let keep = &src[src.find("fn keep_asset(").unwrap()..];
    let keep = &keep[..keep.find("\n}\n").unwrap()];
    assert_eq!(keep.matches("note_refusal(s, device, &words)").count(), 2, "{keep}");
    assert!(keep.contains("note_stored(s, device)"), "{keep}");
    let at = &src[src.find("\"/v1/token/rotate\"").unwrap()..];
    let arm = &at[..at.find("        (Method::").unwrap()];
    assert!(arm.contains("note_refusal(s, &device, &words)"), "{arm}");
}

/// Every 500 "storage" that is the hub's full disk becomes the 507: the
/// routes that write (rotate, pairing) say SQLite's full disk in the
/// hub's words, as push and pictures do.
#[test]
fn the_write_routes_say_sqlites_full_disk_in_the_hubs_words() {
    let src = include_str!("server.rs");
    for route in ["\"/v1/token/rotate\"", "\"/v1/pair\"", "\"/v1/pair/link\""] {
        let at = &src[src.find(route).unwrap()..];
        let arm = &at[..at.find("        (Method::").unwrap_or(at.len())];
        assert!(arm.contains("sql_words(&e)") && !arm.contains("\"storage\", &e.to_string()"), "{route}: {arm}");
    }
}

// TLS under trouble (coordination's list, case 2): once a device is
// TLS-only, plain HTTP refuses it on every route, before anything of the
// request is taken.

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_tls_only_device_is_refused_over_plain_http_on_every_route_and_nothing_is_taken() {
    let dir = scratch("tls-only-routes");
    let server = hub_in(&dir, "hub-key.der", true);
    let old = paired_over_http(&server, "phone");
    let up = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap();
    assert!(pinned(&server, &up.token).pull(None, 1).is_ok(), "the new token's first use");

    let log_len = || learning_skills_hub::lock(&server.hub()).pull(None, 1000).unwrap().changes.len();
    let before = log_len();
    let change = learning_skills_store::change::Change::new(
        learning_skills_store::log::new_uid(),
        "phone".into(),
        "Phone".into(),
        "0000000000001000.000000.phone".into(),
        "lib".into(),
        learning_skills_store::change::Op::NoteCreated {
            uid: learning_skills_store::log::new_uid(),
            parent_uid: None,
            order_key: "a".into(),
            title: "SYNC TEST over plain HTTP".into(),
            slug: "sync-test-plain".into(),
            body: "[]".into(),
        },
    );
    let picture = png();
    let sha = learning_skills_store::assets::sha256_hex(&picture);
    let name = format!("{}.png", learning_skills_store::log::new_uid());
    let pdf = b"%PDF-1.7\nnot for plain HTTP".to_vec();
    let pdf_sha = learning_skills_store::assets::sha256_hex(&pdf);
    let file = format!("files/{}-notes.pdf", &pdf_sha[..8]);
    let pdf_path = dir.join("notes.pdf");
    std::fs::write(&pdf_path, &pdf).unwrap();

    for token in [&up.token, &old] {
        let t = plain(&server, token);
        let refused = |what: &str, r: Result<(), TransportError>| {
            assert!(matches!(r, Err(TransportError::Unauthorized)), "{what}: {r:?}");
        };
        refused("push", t.push(std::slice::from_ref(&change)).map(|_| ()));
        refused("pull", t.pull(None, 10).map(|_| ()));
        refused("pull from a cursor", t.pull_from(&learning_skills_sync::Cursor::default(), 10).map(|_| ()));
        refused("a picture up", t.put_asset(&name, &picture, &sha));
        refused("a picture down", t.get_asset(&name, None).map(|_| ()));
        refused("a file up", t.put_file(&file, &pdf_path, &pdf_sha));
        refused("a file down", t.get_into(&file, &mut Vec::new(), 1 << 20).map(|_| ()));
    }
    assert_eq!(log_len(), before, "nothing stored from plain HTTP");
    for d in ["assets", "assets/files"] {
        let names: Vec<_> = std::fs::read_dir(dir.join(d)).map(|r| r.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        assert!(!names.iter().any(|n| n.to_string_lossy().contains(&name[..8]) || n.to_string_lossy().contains("notes.pdf")), "{d}: {names:?}");
    }
    // And over TLS the same device still works.
    assert!(pinned(&server, &up.token).push(std::slice::from_ref(&change)).is_ok());
    assert_eq!(log_len(), before + 1);
}

// TLS under trouble (case 8): the pairing code, both tokens and the pin
// never reach a log, a debug form or a panic, through pairing by code, the
// upgrade, its rotation and a sync, all at RUST_LOG=trace.

#[test]
fn no_token_code_or_pin_reaches_the_logs_through_pairing_the_upgrade_and_a_panic() {
    let out = scratch("tls-logscan").join("secrets.txt");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", "server::link_tests::tls_log_scan_child", "--include-ignored", "--nocapture", "--test-threads=1"])
        .env("LSA_TLS_LOG_SCAN_OUT", &out)
        .env("RUST_LOG", "trace")
        .env("RUST_BACKTRACE", "1");
    let (ok, printed) = output_within(child, Duration::from_secs(120)).unwrap_or_else(|e| panic!("{e}"));
    assert!(!ok, "the child panics on purpose at its end: {printed}");
    assert!(printed.contains("deliberate panic after the upgrade"), "it got that far: {printed}");
    let secrets = std::fs::read_to_string(&out).unwrap();
    let secrets: Vec<&str> = secrets.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(secrets.len(), 4, "the code, both tokens and the pin");
    for s in secrets {
        assert!(!printed.contains(s), "a secret was printed ({} chars):\n{printed}", s.len());
    }
}

#[test]
#[ignore = "run by no_token_code_or_pin_reaches_the_logs_through_pairing_the_upgrade_and_a_panic, in a child process"]
fn tls_log_scan_child() {
    let Some(out) = std::env::var_os("LSA_TLS_LOG_SCAN_OUT") else { return };
    let server = hub("tls-logscan-child");
    let code = server.new_code();
    let addr = format!("127.0.0.1:{}", server.port);
    // A wrong code first, then the right one.
    let _ = crate::pair(&addr, "000000", "phone", "Phone");
    let paired = crate::pair(&addr, &code, "phone", "Phone").unwrap();
    let up = crate::upgrade("127.0.0.1", server.port, &paired.token, "phone").unwrap().unwrap();
    std::fs::write(&out, format!("{code}\n{}\n{}\n{}\n", paired.token, up.token, up.pin.to_text())).unwrap();
    // A sync over TLS with the new token (its first use ends the
    // rotation), the old one refused after, and a plain-HTTP try.
    let t = pinned(&server, &up.token);
    assert!(t.pull(None, 10).is_ok());
    let old = pinned(&server, &paired.token).pull(None, 1).unwrap_err();
    let plain_try = plain(&server, &up.token).pull(None, 1).unwrap_err();
    eprintln!("{old:?} {old} {plain_try:?} {plain_try}");
    // What a panic would carry: the structs a bug might print.
    panic!("deliberate panic after the upgrade: {paired:?} {up:?} {:?}", up.pin);
}

// TLS under trouble (case 4): rotations raced and left over.

#[test]
fn two_upgrades_at_once_leave_exactly_one_new_token_and_the_old_one_until_its_first_use() {
    let server = hub("rotate-race");
    let old = paired_over_http(&server, "phone");
    let port = server.port;
    let tokens: Vec<String> = std::thread::scope(|s| {
        let a = s.spawn(|| crate::upgrade("127.0.0.1", port, &old, "phone"));
        let b = s.spawn(|| crate::upgrade("127.0.0.1", port, &old, "phone"));
        [a.join().unwrap(), b.join().unwrap()].into_iter().filter_map(|r| r.ok().flatten()).map(|u| u.token).collect()
    });
    assert!(!tokens.is_empty(), "at least one upgrade answered");
    // Until a new token's first use, the old one works over TLS.
    assert!(pinned(&server, &old).pull(None, 1).is_ok());
    let works: Vec<&String> = tokens.iter().filter(|t| pinned(&server, t).pull(None, 1).is_ok()).collect();
    assert_eq!(works.len(), 1, "exactly one new token, not two: {} of {}", works.len(), tokens.len());
    for t in tokens.iter().chain([&old]) {
        let ok = pinned(&server, t).pull(None, 1).is_ok();
        assert_eq!(ok, t == works[0], "after the first use, only that token");
        assert_eq!(plain(&server, t).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
    }
}

#[test]
fn a_rotation_left_over_by_a_hub_restart_still_ends_at_the_new_tokens_first_use() {
    let dir = scratch("rotate-restart");
    let server = hub_in(&dir, "hub-key.der", true);
    let old = paired_over_http(&server, "phone");
    let up = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap();
    // The hub stops before the new token is used (the Mac restarted).
    server.stop();
    let server = hub_in(&dir, "hub-key.der", true);
    assert_eq!(server.pin.unwrap().to_text(), up.pin.to_text(), "the same key after the restart");
    assert!(pinned(&server, &old).pull(None, 1).is_ok(), "the old token still works over TLS");
    assert_eq!(plain(&server, &old).pull(None, 1).unwrap_err(), TransportError::Unauthorized, "but not over plain HTTP");
    assert!(pinned(&server, &up.token).pull(None, 1).is_ok(), "the new one's first use");
    assert_eq!(pinned(&server, &old).pull(None, 1).unwrap_err(), TransportError::Unauthorized);
}

// TLS under trouble (case 6): half-sent requests, half-sent handshakes and
// oversized heads over TLS, held open, while a real device syncs.

fn raw_tls(server: &HubServer) -> rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream> {
    let tcp = std::net::TcpStream::connect(("127.0.0.1", server.tls_port.unwrap())).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    let name = rustls::pki_types::ServerName::try_from("hub.invalid").unwrap();
    rustls::StreamOwned::new(rustls::ClientConnection::new(crate::tls::pinned_config(server.pin.unwrap()).0, name).unwrap(), tcp)
}

fn note_change(n: usize) -> learning_skills_store::change::Change {
    learning_skills_store::change::Change::new(
        learning_skills_store::log::new_uid(),
        "phone".into(),
        "Phone".into(),
        format!("{:016}.000000.phone", 1000 + n),
        "lib".into(),
        learning_skills_store::change::Op::NoteCreated {
            uid: learning_skills_store::log::new_uid(),
            parent_uid: None,
            order_key: "a".into(),
            title: format!("SYNC TEST under load {n}"),
            slug: learning_skills_store::log::new_uid(),
            body: "[]".into(),
        },
    )
}

#[test]
fn a_device_syncs_over_tls_while_others_hold_half_sent_and_oversized_requests() {
    use std::io::{Read, Write};
    let server = hub("tls-trouble-load");
    let old = paired_over_http(&server, "phone");
    let up = crate::upgrade("127.0.0.1", server.port, &old, "phone").unwrap().unwrap();
    let device = pinned(&server, &up.token);
    device.pull(None, 1).unwrap();

    // Held open the whole time: heads cut off, bodies cut off, and
    // handshakes that stop after a few bytes.
    let mut held = Vec::new();
    for i in 0..3 {
        let mut c = raw_tls(&server);
        c.write_all(format!("POST /v1/changes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nX-Half-{i}: ", up.token).as_bytes()).unwrap();
        c.flush().unwrap();
        held.push(c);
    }
    for _ in 0..2 {
        let mut c = raw_tls(&server);
        c.write_all(format!("POST /v1/changes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 4000\r\n\r\n{{\"changes\":[", up.token).as_bytes()).unwrap();
        c.flush().unwrap();
        held.push(c);
    }
    let mut stalled_hellos = Vec::new();
    for _ in 0..2 {
        let mut tcp = std::net::TcpStream::connect(("127.0.0.1", server.tls_port.unwrap())).unwrap();
        tcp.write_all(&[22, 3, 1, 0, 200, 1, 0]).unwrap();
        stalled_hellos.push(tcp);
    }
    // Heads over the limit, each answered and closed.
    let oversized: Vec<_> = (0..3)
        .map(|_| {
            let tls_port = server.tls_port.unwrap();
            let pin = server.pin.unwrap();
            std::thread::spawn(move || {
                let tcp = std::net::TcpStream::connect(("127.0.0.1", tls_port)).unwrap();
                tcp.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
                let name = rustls::pki_types::ServerName::try_from("hub.invalid").unwrap();
                let mut c = rustls::StreamOwned::new(rustls::ClientConnection::new(crate::tls::pinned_config(pin).0, name).unwrap(), tcp);
                let big = "a".repeat(crate::framer::HEAD_MAX + 1024);
                let _ = c.write_all(format!("GET /v1/changes HTTP/1.1\r\nHost: x\r\nX-Big: {big}\r\n\r\n").as_bytes());
                let _ = c.flush();
                let mut got = Vec::new();
                let _ = c.read_to_end(&mut got);
                String::from_utf8_lossy(&got[..got.len().min(40)]).into_owned()
            })
        })
        .collect();

    // Meanwhile the device syncs, every round in good time.
    let before = learning_skills_hub::lock(&server.hub()).pull(None, 1000).unwrap().changes.len();
    for n in 0..10 {
        let start = Instant::now();
        device.push(&[note_change(n)]).unwrap();
        device.pull(None, 1000).unwrap();
        assert!(start.elapsed() < Duration::from_secs(3), "round {n} took {:?}", start.elapsed());
    }
    for t in oversized {
        let got = t.join().unwrap();
        assert!(got.starts_with("HTTP/1.1 4"), "an oversized head is refused: {got:?}");
    }
    let after = learning_skills_hub::lock(&server.hub()).pull(None, 1000).unwrap().changes.len();
    assert_eq!(after - before, 10, "the device's ten, and nothing from the half-sent ones");
    // The half-sent ones never got anything that took.
    for mut c in held {
        c.sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut b = [0u8; 64];
        if let Ok(n) = c.read(&mut b) {
            assert!(!b[..n].starts_with(b"HTTP/1.1 2"), "{:?}", String::from_utf8_lossy(&b[..n]));
        }
    }
    drop(stalled_hellos);
}
