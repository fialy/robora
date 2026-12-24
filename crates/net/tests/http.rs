//! The hub over real HTTP on 127.0.0.1: pairing, auth, and two phones
//! plus the Mac converging.

use learning_skills_core::Library;
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_hub::LocalTransport;
use learning_skills_net::{HttpTransport, HubServer, Options, hello, pair};
use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in, write_meta_in};
use learning_skills_sync::{Transport, TransportError, sync_once};
use rusqlite::Connection;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-net-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db")
}

/// The Mac: a library with a couple of notes, sync on, and its hub.
fn mac(path: &std::path::Path, pushes: Arc<AtomicUsize>) -> (Connection, HubServer) {
    let conn = open_at(path).unwrap();
    let mut lib = Library::new();
    let a = lib.add_for_tests("On the Mac", None);
    lib.get_mut(a).unwrap().blocks = from_markdown("mac text");
    lib.mark_dirty(a);
    save_changes_in(&conn, &mut lib, 1).unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, "Mac").unwrap();
    log::enable_sync(&conn, None).unwrap();
    let lib_id = log::library_id(&conn);
    let mut o = Options::new(path.to_path_buf(), "Test Mac", "hub-1", &lib_id);
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.on_push = Box::new(move || {
        pushes.fetch_add(1, Ordering::SeqCst);
    });
    (conn, HubServer::start(o).unwrap())
}

fn phone(name: &str, library_id: &str) -> Connection {
    let conn = open_in_memory().unwrap();
    write_meta_in(&conn, log::META_DEVICE_NAME, name).unwrap();
    log::enable_sync(&conn, Some(library_id)).unwrap();
    conn
}

fn add_note(conn: &Connection, title: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib.add_for_tests(title, None);
    lib.get_mut(id).unwrap().blocks = from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, 2).unwrap();
}

/// (title, texts) of every note, sorted by title.
fn notes(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let lib = read_library(conn).unwrap();
    let mut out: Vec<_> = lib
        .roots()
        .iter()
        .map(|&id| lib.get(id).unwrap())
        .map(|d| (d.title.text.clone(), d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>()))
        .collect();
    out.sort();
    out
}

#[test]
fn phones_pair_then_sync_with_the_mac_over_http() {
    let path = scratch("sync");
    let pushes = Arc::new(AtomicUsize::new(0));
    let (mac_conn, server) = mac(&path, pushes.clone());
    let addr = format!("127.0.0.1:{}", server.port);

    let h = hello(&addr).unwrap();
    assert_eq!((h.hub_id.as_str(), h.name.as_str(), h.protocol), ("hub-1", "Test Mac", 1));

    // No code shown yet, then a wrong one, then the right one.
    assert_eq!(pair(&addr, "123456", "p1", "Phone 1"), Err(TransportError::Unauthorized));
    let code = server.new_code();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    assert_eq!(pair(&addr, wrong, "p1", "Phone 1"), Err(TransportError::Unauthorized));
    let p1 = pair(&addr, &code, "p1", "Phone 1").unwrap();
    assert_eq!(p1.hub_id, "hub-1");
    // A code works once.
    assert_eq!(pair(&addr, &code, "p2", "Phone 2"), Err(TransportError::Unauthorized));
    let p2 = pair(&addr, &server.new_code(), "p2", "Phone 2").unwrap();
    assert_eq!(server.devices().len(), 2);

    // Without a token, or with a wrong one: 401.
    assert_eq!(HttpTransport::new(&addr, "nope").pull(None, 10).unwrap_err(), TransportError::Unauthorized);

    let mac_t = LocalTransport { hub: server.hub() };
    sync_once(&mac_conn, &mac_t).unwrap();
    let (c1, c2) = (phone("Phone 1", &p1.library_id), phone("Phone 2", &p2.library_id));
    let (t1, t2) = (HttpTransport::new(&addr, &p1.token), HttpTransport::new(&addr, &p2.token));
    sync_once(&c1, &t1).unwrap();
    sync_once(&c2, &t2).unwrap();
    assert_eq!(notes(&c1), notes(&mac_conn));

    add_note(&c1, "From phone 1", "one");
    add_note(&c2, "From phone 2", "two");
    add_note(&mac_conn, "From the Mac", "three");
    for _ in 0..3 {
        sync_once(&c1, &t1).unwrap();
        sync_once(&c2, &t2).unwrap();
        sync_once(&mac_conn, &mac_t).unwrap();
    }
    assert_eq!(notes(&c1), notes(&mac_conn));
    assert_eq!(notes(&c2), notes(&mac_conn));
    assert_eq!(notes(&mac_conn).len(), 4);
    assert!(pushes.load(Ordering::SeqCst) >= 2, "the Mac hears about pushes");

    // Removing a phone revokes its token at once.
    server.remove_device("p2").unwrap();
    assert_eq!(sync_once(&c2, &t2).unwrap_err().to_string(), TransportError::Unauthorized.to_string());

    server.stop();
    assert!(matches!(hello(&addr), Err(TransportError::Offline)), "stopped: nothing answers");
}

/// A remove the pairing table refuses (a write that fails) is returned:
/// the phone stays paired, listed, and its token still works. Once the
/// table takes it, the phone goes and its token stops (unpair-failure-
/// said.md, tests 1 and 3).
#[test]
fn a_remove_that_fails_leaves_the_phone_paired_and_says_so() {
    let path = scratch("unpair-fails");
    let (_mac_conn, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("127.0.0.1:{}", server.port);
    let p1 = pair(&addr, &server.new_code(), "p1", "Phone 1").unwrap();
    let c1 = phone("Phone 1", &p1.library_id);
    let t1 = HttpTransport::new(&addr, &p1.token);
    sync_once(&c1, &t1).unwrap();
    // The table refuses deletes, as a full or read-only disk would.
    let other = Connection::open(&path).unwrap();
    other.execute_batch("CREATE TRIGGER refuse_unpair BEFORE DELETE ON paired_devices BEGIN SELECT RAISE(ABORT, 'test: no delete'); END;").unwrap();
    assert!(server.remove_device("p1").is_err(), "the failure is returned");
    assert_eq!(server.devices().iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), ["p1"], "still listed");
    sync_once(&c1, &t1).expect("its token still works");
    // Then it works: gone, and its token stops.
    other.execute_batch("DROP TRIGGER refuse_unpair").unwrap();
    server.remove_device("p1").unwrap();
    assert!(server.devices().is_empty());
    assert_eq!(sync_once(&c1, &t1).unwrap_err().to_string(), TransportError::Unauthorized.to_string());
    server.stop();
}

/// Pairing by code takes a device id of 1 to 64 bytes and a name of at
/// most 200, neither with control or bidi characters (a name shown in the
/// Mac's list can't pass for another's). Checked before the code is
/// taken: a refused pairing leaves the code as it was, and no device.
#[test]
fn pairing_by_code_checks_the_device_id_and_name_first() {
    let path = scratch("pair-fields");
    let (_mac, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("127.0.0.1:{}", server.port);
    let code = server.new_code();
    let long_name = "x".repeat(201);
    let long_id = "x".repeat(65);
    for (id, name) in [
        ("", "Phone"),
        (long_id.as_str(), "Phone"),
        ("p1", long_name.as_str()),
        ("p1", "Phone\u{202E}enohP"),
        ("p1", "Phone\u{2066}x"),
        ("p1", "Phone\nMac"),
        ("p1\u{0}", "Phone"),
        ("p1\u{200F}", "Phone"),
    ] {
        assert!(matches!(pair(&addr, &code, id, name), Err(TransportError::Permanent(_))), "{id:?} {name:?}");
    }
    assert!(server.devices().is_empty());
    assert!(pair(&addr, &code, "p1", "Sam\u{2019}s 👨\u{200D}👩\u{200D}👧 iPad").is_ok(), "the code still works, and a joiner in an emoji is fine");
}

/// A hub error (here, a table gone) is answered 500 "storage" with
/// "server error": never the database's own words, which can name its
/// tables or files. The code stays as it was.
#[test]
fn a_storage_error_is_answered_without_its_own_words() {
    let path = scratch("storage-words");
    let (mac_conn, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("127.0.0.1:{}", server.port);
    let p = pair(&addr, &server.new_code(), "p1", "Phone").unwrap();
    mac_conn.execute_batch("DROP TABLE assets").unwrap();
    let r = ureq::get(&format!("http://{addr}/v1/assets")).set("x-protocol", "1").set("Authorization", &format!("Bearer {}", p.token)).call();
    let Err(ureq::Error::Status(500, r)) = r else { panic!("{r:?}") };
    let body: serde_json::Value = serde_json::from_str(&r.into_string().unwrap()).unwrap();
    assert_eq!((body["error"].as_str(), body["message"].as_str()), (Some("storage"), Some("server error")), "{body}");
}

#[test]
fn a_wrong_protocol_and_a_big_push_are_refused() {
    let path = scratch("limits");
    let (_mac, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("http://127.0.0.1:{}", server.port);
    let r = ureq::get(&format!("{addr}/v1/hello")).set("X-Protocol", "2").call();
    match r {
        Err(ureq::Error::Status(426, resp)) => assert_eq!(resp.header("X-Protocol"), Some("1")),
        other => panic!("{other:?}"),
    }
    let p = pair(&addr, &server.new_code(), "p", "P").unwrap();
    let many: Vec<String> = (0..101).map(|i| format!("{{\"v\":1,\"id\":\"{i}\"}}")).collect();
    let r = ureq::post(&format!("{addr}/v1/changes"))
        .set("Authorization", &format!("Bearer {}", p.token))
        .send_json(serde_json::json!({ "changes": many }));
    assert!(matches!(r, Err(ureq::Error::Status(413, _))));
}

/// A note over the hub's 2 MiB: the real hub answers 413, the client
/// calls it too big, and the round names the note and keeps it pending;
/// once shorter it reaches the Mac.
#[test]
fn a_note_too_big_for_the_hub_is_named_and_goes_once_shorter() {
    let path = scratch("too-big");
    let (mac_conn, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("127.0.0.1:{}", server.port);
    let p = pair(&addr, &server.new_code(), "p", "Phone").unwrap();
    let t = HttpTransport::new(&addr, &p.token);
    let phone = phone("Phone", &log::library_id(&mac_conn));
    add_note(&phone, "Huge", &"word ".repeat(600_000)); // 3 MB
    let uid: String = phone.query_row("SELECT uid FROM cards WHERE title = 'Huge'", [], |r| r.get(0)).unwrap();

    let r = sync_once(&phone, &t).expect("the round goes on");
    assert_eq!(r.too_big, std::slice::from_ref(&uid));
    let left: i64 = phone.query_row("SELECT count(*) FROM pending_changes WHERE uid = ? AND pushed = 0", [&uid], |r| r.get(0)).unwrap();
    assert_eq!(left, 1);

    let mut lib = read_library(&phone).unwrap();
    let id = *lib.roots().iter().find(|&&id| lib.get(id).unwrap().title.text == "Huge").unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("cut down");
    lib.mark_dirty(id);
    save_changes_in(&phone, &mut lib, 3).unwrap();
    let r = sync_once(&phone, &t).unwrap();
    assert!(r.too_big.is_empty());
    sync_once(&mac_conn, &LocalTransport { hub: server.hub() }).unwrap();
    assert!(notes(&mac_conn).contains(&("Huge".to_string(), vec!["cut down".to_string()])), "{:?}", notes(&mac_conn));
}

/// A hub on 127.0.0.1 that answers the next `times` requests with
/// `status` and `body`: its port.
fn fake_answer(status: &'static str, body: String, times: usize) -> (u16, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        for _ in 0..times {
            let (mut s, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                head.push(b[0]);
            }
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nX-Protocol: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body.as_bytes());
        }
    });
    (port, server)
}

/// An error answer's body is read for its message only up to the same
/// cap: a hub can't make the client hold a huge one.
#[test]
fn an_error_answer_over_the_clients_cap_is_not_read() {
    let pad = "x".repeat(learning_skills_net::MAX_ANSWER_BYTES + 1024);
    let body = serde_json::json!({ "pad": pad, "error": "storage", "message": "from the body" }).to_string();
    let (port, server) = fake_answer("413 Payload Too Large", body, 1);
    let e = HttpTransport::new(&format!("127.0.0.1:{port}"), "token").pull(None, 200).unwrap_err();
    assert!(!format!("{e:?}").contains("from the body"), "{e:?}");
    let _ = server.join();
}

/// One answer bigger than the client takes (EDGE-CASES.md, 2026-12-20):
/// refused as a bad answer before any of it is applied, and the cursor
/// doesn't move. A good hub caps its answers far below this.
#[test]
fn an_answer_over_the_clients_cap_is_refused_and_nothing_is_applied() {
    // A real change from another device, so the answer would apply.
    let other = phone("Other", "lib-cap");
    add_note(&other, "From afar", "far words");
    let payload: String = other.query_row("SELECT payload FROM pending_changes ORDER BY rowid LIMIT 1", [], |r| r.get(0)).unwrap();
    let pad = "x".repeat(learning_skills_net::MAX_ANSWER_BYTES + 1024);
    let body = serde_json::json!({ "pad": pad, "changes": [{ "seq": 1, "id": "c1", "payload": payload }], "next_cursor": 1, "has_more": false }).to_string();

    // The transport's pull, then the round's.
    let (port, server) = fake_answer("200 OK", body, 2);
    let p = phone("Phone", "lib-cap");
    let t = HttpTransport::new(&format!("127.0.0.1:{port}"), "token");
    let e = t.pull(None, 200).unwrap_err();
    assert!(matches!(&e, TransportError::Permanent(m) if m.contains("bad answer")), "{e:?}");
    assert!(sync_once(&p, &HttpTransport::new(&format!("127.0.0.1:{port}"), "token")).is_err());
    assert_eq!(notes(&p), vec![], "nothing applied");
    assert_eq!(learning_skills_store::read_meta_in(&p, log::META_CURSOR), None, "the cursor hasn't moved");
    let _ = server.join();
}

/// 8a: the hub says it reads chats, checks every chat op's values and
/// fields, and refuses a whole push with a bad one (nothing stored).
#[test]
fn the_hub_reads_chats_and_refuses_a_bad_chat_op_whole() {
    let path = scratch("chats");
    let (_mac, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("http://127.0.0.1:{}", server.port);
    let hello: serde_json::Value = ureq::get(&format!("{addr}/v1/hello")).set("X-Protocol", "1").call().unwrap().into_json().unwrap();
    assert_eq!(hello["chats"], 1);
    let p = pair(&addr, &server.new_code(), "p", "P").unwrap();
    assert_eq!(HttpTransport::new(&addr, &p.token).reads_chats(), Ok(true));
    let auth = format!("Bearer {}", p.token);
    let lib = p.library_id.clone();
    let change = |id: &str, op: serde_json::Value| {
        serde_json::json!({"v":1,"id":id,"device":"p","device_name":"P","uid":op.get("chat_uid").or(op.get("uid")).unwrap(),"hlc":format!("{}.0.p", 1_766_260_000_000_i64),"library_id":lib,"enc":"none","op":op}).to_string()
    };
    let line = |kind: &str, provider: &str, part: u32, parts: u32, text: &str| serde_json::json!({"type":"ChatLineAdded","uid":"l1","chat_uid":"c1","kind":kind,"text":text,"ts":1,"provider":provider,"part":part,"parts":parts});
    let note = change("n1", serde_json::json!({"type":"NoteRenamed","uid":"u","title":"SYNC TEST t"}));
    let push = |changes: Vec<String>| match ureq::post(&format!("{addr}/v1/changes")).set("Authorization", &auth).send_json(serde_json::json!({ "changes": changes })) {
        Ok(r) => (r.status(), String::new()),
        Err(ureq::Error::Status(s, r)) => (s, r.into_string().unwrap()),
        Err(e) => panic!("{e}"),
    };
    let stored = || -> usize {
        let v: serde_json::Value = ureq::get(&format!("{addr}/v1/changes?after=0&limit=500")).set("Authorization", &auth).call().unwrap().into_json().unwrap();
        v["changes"].as_array().unwrap().iter().filter(|c| ["n1", "c1", "x"].contains(&c["id"].as_str().unwrap())).count()
    };
    let mut extra = line("user", "claude", 1, 1, "hi");
    extra["secret"] = "claude_session".into();
    let bad = [
        line("tool", "claude", 1, 1, "hi"),
        line("user", "gpt", 1, 1, "hi"),
        line("user", "claude", 2, 1, "hi"),
        line("user", "claude", 0, 1, "hi"),
        line("user", "claude", 1, 1, &"x".repeat(256 * 1024 + 1)),
        serde_json::json!({"type":"ChatRenamed","uid":"c1","title":"é".repeat(201)}),
        extra,
    ];
    for op in bad {
        let (status, body) = push(vec![note.clone(), change("x", op.clone())]);
        assert_eq!(status, 400, "{op}");
        assert!(body.contains("bad_change"), "{body}");
        assert_eq!(stored(), 0, "nothing stored, the note with it neither: {op}");
    }
    let good = vec![note, change("c1", serde_json::json!({"type":"ChatCreated","uid":"c1","created":1})), change("x", line("assistant", "ollama", 1, 1, "SYNC TEST 🌳"))];
    assert_eq!(push(good).0, 200);
    assert_eq!(stored(), 3);
}

/// 8a: an older hub's `hello` says nothing of chats: they don't go to it.
#[test]
fn an_older_hub_doesnt_read_chats() {
    let body = serde_json::json!({ "hub_id": "h", "name": "Old Mac", "protocol": 1, "ai": null }).to_string();
    let (port, server) = fake_answer("200 OK", body, 1);
    assert_eq!(HttpTransport::new(&format!("127.0.0.1:{port}"), "token").reads_chats(), Ok(false));
    let _ = server.join();
}

/// The list of pictures needs a good token: none, a wrong one and a
/// malformed header are each 401 "unauthorized", and nothing is listed.
#[test]
fn the_picture_list_is_refused_without_a_good_token() {
    let path = scratch("asset-list-auth");
    let (_mac, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let url = format!("http://127.0.0.1:{}/v1/assets?since=0&limit=10", server.port);
    for auth in [None, Some("Bearer wrong"), Some("Basic abc"), Some("Bearer ")] {
        let mut r = ureq::get(&url).set("x-protocol", "1");
        if let Some(a) = auth {
            r = r.set("Authorization", a);
        }
        let Err(ureq::Error::Status(401, r)) = r.call() else { panic!("{auth:?}") };
        let body: serde_json::Value = serde_json::from_str(&r.into_string().unwrap()).unwrap();
        assert_eq!(body["error"], "unauthorized", "{auth:?}");
    }
}

/// Port 0 is no hub: each call fails at once as a plain error, and never
/// reaches anything.
#[test]
fn port_0_is_refused_by_every_client_call() {
    assert!(hello("127.0.0.1:0").is_err());
    assert!(pair("127.0.0.1:0", "123456", "p1", "Phone").is_err());
    let t = HttpTransport::new("127.0.0.1:0", "token");
    assert!(t.pull(None, 10).is_err());
}

/// 0a: the hub says it reads AI-access changes, checks each one, and
/// refuses a whole push with a bad one (nothing stored); an older hub
/// says nothing, so none go to it.
#[test]
fn the_hub_reads_ai_access_and_refuses_a_bad_one_whole() {
    let path = scratch("ai-access");
    let (_mac, server) = mac(&path, Arc::new(AtomicUsize::new(0)));
    let addr = format!("http://127.0.0.1:{}", server.port);
    let hello: serde_json::Value = ureq::get(&format!("{addr}/v1/hello")).set("X-Protocol", "1").call().unwrap().into_json().unwrap();
    assert_eq!(hello["ai_access"], 1);
    let p = pair(&addr, &server.new_code(), "p", "P").unwrap();
    assert_eq!(HttpTransport::new(&addr, &p.token).reads_ai_access(), Ok(true));
    let auth = format!("Bearer {}", p.token);
    let lib = p.library_id.clone();
    let change = |id: &str, op: serde_json::Value| {
        serde_json::json!({"v":1,"id":id,"device":"p","device_name":"P","uid":"u","hlc":format!("{}.0.p", 1_766_260_000_000_i64),"library_id":lib,"enc":"none","op":op}).to_string()
    };
    let set = |level: &str, mark: &str, covers: usize| serde_json::json!({"type":"NoteAiAccessSet","uid":"u","mark":mark,"level":level,"covers":vec!["m0"; covers]});
    let push = |changes: Vec<String>| match ureq::post(&format!("{addr}/v1/changes")).set("Authorization", &auth).send_json(serde_json::json!({ "changes": changes })) {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(s, _)) => s,
        Err(e) => panic!("{e}"),
    };
    let stored = || -> usize {
        let v: serde_json::Value = ureq::get(&format!("{addr}/v1/changes?after=0&limit=500")).set("Authorization", &auth).call().unwrap().into_json().unwrap();
        v["changes"].as_array().unwrap().iter().filter(|c| ["n1", "x"].contains(&c["id"].as_str().unwrap())).count()
    };
    let note = change("n1", serde_json::json!({"type":"NoteRenamed","uid":"u","title":"SYNC TEST t"}));
    let mut extra = set("locked", "m1", 0);
    extra["secret"] = "x".into();
    let mut long_cover = set("locked", "m1", 0);
    long_cover["covers"] = serde_json::json!(["c".repeat(65)]);
    let mut empty_cover = set("locked", "m1", 0);
    empty_cover["covers"] = serde_json::json!([""]);
    for op in [set("open", "m1", 0), set("locked", "", 0), set("locked", &"m".repeat(65), 0), set("locked", "m1", 1001), long_cover, empty_cover, extra] {
        assert_eq!(push(vec![note.clone(), change("x", op.clone())]), 400, "{op}");
        assert_eq!(stored(), 0, "nothing stored: {op}");
    }
    assert_eq!(push(vec![note, change("x", set("locked", "m1", 1))]), 200);
    assert_eq!(stored(), 2);

    let body = serde_json::json!({ "hub_id": "h", "name": "Old Mac", "protocol": 1, "ai": null, "chats": 1 }).to_string();
    let (port, old) = fake_answer("200 OK", body, 1);
    assert_eq!(HttpTransport::new(&format!("127.0.0.1:{port}"), "token").reads_ai_access(), Ok(false));
    let _ = old.join();
}
