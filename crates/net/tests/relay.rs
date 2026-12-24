//! The AI relay over real HTTP on 127.0.0.1 (ios-chat.md §1.7), with a
//! fake Mac: auth, every field's check, one device's turns, the long poll
//! off the hub thread, asks, the switch, unpairing, and a main thread that
//! never answers.

use learning_skills_net::relay::{AiRelay, LOG_MAX_BYTES, MESSAGE_MAX, MacBusy, Mailbox, PhoneLine, RelayEvent, StartError, TurnLog};
use learning_skills_net::{HubServer, Options, pair};
use learning_skills_store::{log, open_at};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The Mac, faked.
#[derive(Default)]
struct Fake {
    provider: Mutex<Option<String>>,
    busy: Mutex<Option<StartError>>,
    started: Mutex<Vec<(String, String, Option<String>)>>,
    /// Each start's phone line (2b), in order.
    lines: Mutex<Vec<Option<PhoneLine>>>,
    turns: Mutex<HashMap<u64, (String, Arc<TurnLog>)>>,
    asks: Mutex<HashMap<u64, String>>,
    stopped: Mutex<Vec<u64>>,
    removed: Mutex<Vec<String>>,
}

impl AiRelay for Fake {
    fn provider(&self) -> Option<String> {
        self.provider.lock().unwrap().clone()
    }
    fn start(&self, device: &str, message: String, note: Option<String>, line: Option<PhoneLine>) -> Result<u64, StartError> {
        if let Some(e) = *self.busy.lock().unwrap() {
            return Err(e);
        }
        self.started.lock().unwrap().push((device.into(), message, note));
        self.lines.lock().unwrap().push(line);
        let mut t = self.turns.lock().unwrap();
        let n = t.len() as u64 + 1;
        t.insert(n, (device.into(), TurnLog::new()));
        Ok(n)
    }
    fn stop(&self, device: &str, turn: u64) -> Result<bool, MacBusy> {
        let mine = self.turns.lock().unwrap().get(&turn).is_some_and(|(d, _)| d == device);
        if mine {
            self.stopped.lock().unwrap().push(turn);
        }
        Ok(mine)
    }
    fn answer(&self, device: &str, ask: u64, _yes: bool) -> Result<bool, MacBusy> {
        let mut a = self.asks.lock().unwrap();
        Ok(a.get(&ask).is_some_and(|d| d == device) && a.remove(&ask).is_some())
    }
    fn log(&self, device: &str, turn: u64) -> Option<Arc<TurnLog>> {
        self.turns.lock().unwrap().get(&turn).filter(|(d, _)| d == device).map(|(_, l)| l.clone())
    }
    fn device_removed(&self, device: &str) {
        self.removed.lock().unwrap().push(device.into());
    }
}

struct Hub {
    server: HubServer,
    path: std::path::PathBuf,
    addr: String,
    fake: Arc<Fake>,
}

fn hub(name: &str, poll_wait: Duration) -> Hub {
    let dir = std::env::temp_dir().join(format!("lsa-relay-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let fake = Arc::new(Fake::default());
    *fake.provider.lock().unwrap() = Some("claude".into());
    let mut o = Options::new(path.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
    o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.ai = Some(fake.clone());
    o.poll_wait = poll_wait;
    let server = HubServer::start(o).unwrap();
    let addr = format!("127.0.0.1:{}", server.port);
    Hub { server, path, addr, fake }
}

fn token(h: &Hub, device: &str) -> String {
    let code = h.server.new_code();
    pair(&h.addr, &code, device, device).unwrap().token
}

/// (status, body).
fn call(h: &Hub, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> (u16, Value) {
    let mut r = ureq::request(method, &format!("http://{}{path}", h.addr)).set("X-Protocol", "1");
    if let Some(t) = token {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    let res = match body {
        Some(b) => r.send_json(b),
        None => r.call(),
    };
    let resp = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => panic!("{e}"),
    };
    let status = resp.status();
    (status, resp.into_json().unwrap_or(Value::Null))
}

fn turn(h: &Hub, t: &str, message: &str) -> u64 {
    let (status, b) = call(h, "POST", "/v1/ai/turns", Some(t), Some(json!({ "message": message, "note": null, "chat": null })));
    assert_eq!(status, 200, "{b}");
    b["turn"].as_u64().unwrap()
}

fn log_of(h: &Hub, n: u64) -> Arc<TurnLog> {
    h.fake.turns.lock().unwrap()[&n].1.clone()
}

const LONG: Duration = Duration::from_secs(30);

#[test]
fn a_token_is_needed_and_hello_says_whether_the_relay_is_on() {
    let h = hub("auth", LONG);
    for path in ["/v1/ai/turns", "/v1/ai/turns/1/stop", "/v1/ai/asks/1"] {
        assert_eq!(call(&h, "POST", path, None, Some(json!({}))).0, 401, "{path}");
        assert_eq!(call(&h, "POST", path, Some("nope"), Some(json!({}))).0, 401, "{path}");
    }
    assert_eq!(call(&h, "GET", "/v1/ai/turns/1/events", None, None).0, 401);
    let (_, hello) = call(&h, "GET", "/v1/hello", None, None);
    assert_eq!(hello["ai"], Value::Null, "no phone paired yet: null");
    let _t = token(&h, "p1");
    let (_, hello) = call(&h, "GET", "/v1/hello", None, None);
    assert_eq!(hello["ai"], json!({ "relay": true, "provider": "claude" }));
    *h.fake.provider.lock().unwrap() = None;
    let (_, hello) = call(&h, "GET", "/v1/hello", None, None);
    assert_eq!(hello["ai"], Value::Null, "off: null");
}

#[test]
fn off_every_endpoint_answers_relay_off() {
    let h = hub("off", LONG);
    let t = token(&h, "p1");
    let n = turn(&h, &t, "hi");
    *h.fake.provider.lock().unwrap() = None;
    let cases = [
        call(&h, "POST", "/v1/ai/turns", Some(&t), Some(json!({ "message": "hi" }))),
        call(&h, "GET", &format!("/v1/ai/turns/{n}/events"), Some(&t), None),
        call(&h, "POST", &format!("/v1/ai/turns/{n}/stop"), Some(&t), Some(json!({}))),
        call(&h, "POST", "/v1/ai/asks/1", Some(&t), Some(json!({ "yes": true }))),
    ];
    for (status, b) in cases {
        assert_eq!((status, b["error"].as_str()), (403, Some("relay_off")));
    }
    assert_eq!(h.fake.started.lock().unwrap().len(), 1, "nothing started while off");
}

#[test]
fn every_field_is_checked_before_the_mac_is_asked() {
    let h = hub("fields", LONG);
    let t = token(&h, "p1");
    let bad = |body: Value| call(&h, "POST", "/v1/ai/turns", Some(&t), Some(body));
    assert_eq!(bad(json!({ "message": "" })).0, 400, "empty");
    assert_eq!(bad(json!({ "message": "   " })).0, 400, "blank");
    assert_eq!(bad(json!({ "message": 7 })).0, 400);
    assert_eq!(bad(json!({})).0, 400, "missing");
    assert_eq!(bad(json!({ "message": "x".repeat(MESSAGE_MAX + 1) })).0, 413);
    assert_eq!(bad(json!({ "message": "hi", "tool": "delete_note" })), (400, json!({ "error": "unknown_field", "message": "unknown field \"tool\"" })));
    assert_eq!(bad(json!({ "message": "hi", "note": "has space" })).0, 400);
    assert_eq!(bad(json!({ "message": "hi", "note": "x".repeat(65) })).0, 400);
    assert_eq!(bad(json!({ "message": "hi", "note": 5 })).0, 400);
    // 2b: a chat goes with its line and the line's clock time, all three.
    let (status, b) = bad(json!({ "message": "hi", "chat": CHAT }));
    assert_eq!((status, b["error"].as_str()), (400, Some("bad_request")), "chat alone");
    assert_eq!(bad(json!(["hi"])).0, 400);
    assert!(h.fake.started.lock().unwrap().is_empty(), "none reached the Mac");
    // Fine ones.
    assert_eq!(bad(json!({ "message": "x".repeat(MESSAGE_MAX) })).0, 200);
    assert_eq!(bad(json!({ "message": "about this", "note": "0b0e5c1e-1d2f-4c63-9a1b-6a7d1e2f3a4b" })).0, 200);
    assert_eq!(
        h.fake.started.lock().unwrap()[1],
        ("p1".to_string(), "about this".to_string(), Some("0b0e5c1e-1d2f-4c63-9a1b-6a7d1e2f3a4b".to_string()))
    );
    // Asks.
    let ask = |body: Value| call(&h, "POST", "/v1/ai/asks/1", Some(&t), Some(body)).0;
    assert_eq!(ask(json!({})), 400);
    assert_eq!(ask(json!({ "yes": "yes" })), 400);
    assert_eq!(ask(json!({ "yes": true, "also": 1 })), 400);
    // Paths.
    assert_eq!(call(&h, "GET", "/v1/ai/turns/1x/events", Some(&t), None).0, 404);
    assert_eq!(call(&h, "GET", "/v1/ai/turns/+1/events", Some(&t), None).0, 404);
}

const CHAT: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
const LINE: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a60";

fn clock(ms: u64) -> String {
    learning_skills_store::hlc::Hlc { wall_ms: ms, counter: 0, device: "phone".into() }.to_string()
}

/// 2b: a phone's line (its chat, its uid, its clock time) is checked here
/// and reaches the Mac as given; each part malformed is 400 and reaches
/// nothing.
#[test]
fn a_phone_line_is_checked_and_reaches_the_mac() {
    let h = hub("line", LONG);
    let t = token(&h, "p1");
    let post = |body: Value| call(&h, "POST", "/v1/ai/turns", Some(&t), Some(body));
    let hlc = clock(1_800_000_000_000);
    let bad = [
        json!({ "message": "hi", "chat": CHAT, "line": LINE }),
        json!({ "message": "hi", "line": LINE, "hlc": hlc }),
        json!({ "message": "hi", "chat": CHAT, "hlc": hlc }),
        json!({ "message": "hi", "chat": "a-chat", "line": LINE, "hlc": hlc }),
        json!({ "message": "hi", "chat": CHAT, "line": format!("{LINE}0"), "hlc": hlc }),
        json!({ "message": "hi", "chat": CHAT.replace('-', "x"), "line": LINE, "hlc": hlc }),
        json!({ "message": "hi", "chat": CHAT.to_uppercase().replace("0190", "Z190"), "line": LINE, "hlc": hlc }),
        json!({ "message": "hi", "chat": CHAT, "line": LINE, "hlc": "soon" }),
        json!({ "message": "hi", "chat": CHAT, "line": LINE, "hlc": 5 }),
        json!({ "message": "hi", "chat": 5, "line": LINE, "hlc": hlc }),
    ];
    for b in bad {
        let (status, got) = post(b.clone());
        assert_eq!((status, got["error"].as_str()), (400, Some("bad_request")), "{b}");
    }
    assert!(h.fake.started.lock().unwrap().is_empty(), "none reached the Mac");
    // Without one: as before, a new chat on the Mac.
    assert_eq!(post(json!({ "message": "hi", "chat": null, "line": null, "hlc": null })).0, 200);
    let (status, b) = post(json!({ "message": "SYNC TEST hi", "note": null, "chat": CHAT, "line": LINE, "hlc": hlc }));
    assert_eq!(status, 200, "{b}");
    assert_eq!(
        *h.fake.lines.lock().unwrap(),
        [None, Some(PhoneLine { chat: CHAT.into(), line: LINE.into(), hlc: hlc.clone() })]
    );
}

/// The Mac's refusals of a phone's line, each with its own answer, in
/// plain words.
#[test]
fn the_macs_refusals_of_a_line_have_their_own_answers() {
    let h = hub("line-refused", LONG);
    let t = token(&h, "p1");
    let body = json!({ "message": "SYNC TEST hi", "chat": CHAT, "line": LINE, "hlc": clock(1_800_000_000_000) });
    for (e, status, code) in [
        (StartError::Gone, 410, "chat_gone"),
        (StartError::Taken, 409, "line_conflict"),
        (StartError::Answered, 409, "answered"),
        (StartError::Behind, 409, "behind"),
        (StartError::FarAhead, 400, "clock"),
        (StartError::NotReady, 409, "chats_not_ready"),
        (StartError::NoAi, 403, "no_ai"),
        (StartError::NotForPhone { local: false }, 403, "ai_not_for_phone"),
        (StartError::NotForPhone { local: true }, 403, "ai_not_for_phone"),
    ] {
        *h.fake.busy.lock().unwrap() = Some(e);
        let (got, b) = call(&h, "POST", "/v1/ai/turns", Some(&t), Some(body.clone()));
        assert_eq!((got, b["error"].as_str()), (status, Some(code)), "{e:?}");
        assert!(b["message"].as_str().is_some_and(|m| m.len() > 20), "{e:?}: {b}");
        if e == (StartError::NotForPhone { local: false }) {
            assert_eq!(b["message"], "Your Mac's AI is OpenRouter, which can't answer for the iPhone yet. To use it from the phone, choose Claude or Ollama in Settings \u{203A} AI.");
        }
        if e == (StartError::NotForPhone { local: true }) {
            assert_eq!(b["message"], "Your Mac's AI runs only on the Mac, and can't answer for the iPhone yet. To use it from the phone, choose Claude or Ollama in Settings \u{203A} AI.");
        }
    }
}

#[test]
fn busy_is_409_and_a_slow_mac_is_503() {
    let h = hub("busy", LONG);
    let t = token(&h, "p1");
    *h.fake.busy.lock().unwrap() = Some(StartError::Busy);
    let (status, b) = call(&h, "POST", "/v1/ai/turns", Some(&t), Some(json!({ "message": "hi" })));
    assert_eq!((status, b["error"].as_str()), (409, Some("busy")));
    *h.fake.busy.lock().unwrap() = Some(StartError::MacBusy);
    let (status, b) = call(&h, "POST", "/v1/ai/turns", Some(&t), Some(json!({ "message": "hi" })));
    assert_eq!((status, b["error"].as_str()), (503, Some("mac_busy")));
}

#[test]
fn a_device_sees_and_stops_only_its_own_turns() {
    let h = hub("own", LONG);
    let (t1, t2) = (token(&h, "p1"), token(&h, "p2"));
    let n = turn(&h, &t1, "hi");
    assert_eq!(call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=0"), Some(&t2), None).0, 404);
    assert_eq!(call(&h, "POST", &format!("/v1/ai/turns/{n}/stop"), Some(&t2), Some(json!({}))).0, 404);
    assert!(h.fake.stopped.lock().unwrap().is_empty());
    assert_eq!(call(&h, "POST", &format!("/v1/ai/turns/{n}/stop"), Some(&t1), None).0, 200);
    assert_eq!(*h.fake.stopped.lock().unwrap(), vec![n]);
    assert_eq!(call(&h, "GET", "/v1/ai/turns/99/events", Some(&t1), None).0, 404);
}

#[test]
fn the_long_poll_answers_when_an_event_comes_or_after_its_wait() {
    let h = hub("poll", Duration::from_millis(400));
    let t = token(&h, "p1");
    let n = turn(&h, &t, "hi");
    let log = log_of(&h, n);
    // Nothing comes: after the wait, empty.
    let start = Instant::now();
    let (status, b) = call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=0"), Some(&t), None);
    assert_eq!((status, b), (200, json!({ "events": [], "done": false })));
    assert!(start.elapsed() >= Duration::from_millis(350), "it waited");
    // One comes while it waits: answered then.
    let l = log.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        l.push(RelayEvent::Text("A tree".into()));
    });
    let start = Instant::now();
    let (_, b) = call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=0"), Some(&t), None);
    assert!(start.elapsed() < Duration::from_millis(350), "not the whole wait");
    assert_eq!(b, json!({ "events": [{ "n": 1, "kind": "text", "text": "A tree" }], "done": false }));
    log.push(RelayEvent::Ask { id: 4, words: "Delete “Trees”?".into(), delete: true });
    log.push(RelayEvent::Done);
    let (_, b) = call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=1"), Some(&t), None);
    assert_eq!(
        b,
        json!({ "events": [{ "n": 2, "kind": "ask", "id": 4, "words": "Delete “Trees”?", "delete": true }, { "n": 3, "kind": "done" }], "done": true }),
        "only the later ones"
    );
}

#[test]
fn long_polls_never_hold_up_sync_and_a_third_is_answered_at_once() {
    let h = Arc::new(hub("waiters", Duration::from_millis(1500)));
    let t = token(&h, "p1");
    let n = turn(&h, &t, "hi");
    let polls: Vec<_> = (0..2)
        .map(|_| {
            let (h, t) = (h.clone(), t.clone());
            std::thread::spawn(move || call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=0"), Some(&t), None))
        })
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    assert_eq!(call(&h, "GET", "/v1/changes?after=0", Some(&t), None).0, 200, "sync, while two polls wait");
    assert_eq!(call(&h, "GET", "/v1/hello", None, None).0, 200);
    let (status, b) = call(&h, "GET", &format!("/v1/ai/turns/{n}/events?after=0"), Some(&t), None);
    assert_eq!((status, b["events"].as_array().map(Vec::len)), (200, Some(0)));
    assert!(start.elapsed() < Duration::from_millis(500), "the third poll and sync at once: {:?}", start.elapsed());
    for p in polls {
        assert_eq!(p.join().unwrap().0, 200);
    }
}

#[test]
fn a_question_is_answered_once() {
    let h = hub("ask", LONG);
    let (t1, t2) = (token(&h, "p1"), token(&h, "p2"));
    h.fake.asks.lock().unwrap().insert(4, "p1".into());
    assert_eq!(call(&h, "POST", "/v1/ai/asks/4", Some(&t2), Some(json!({ "yes": true }))).0, 410, "not its question");
    assert_eq!(call(&h, "POST", "/v1/ai/asks/4", Some(&t1), Some(json!({ "yes": false }))).0, 200);
    assert_eq!(call(&h, "POST", "/v1/ai/asks/4", Some(&t1), Some(json!({ "yes": true }))).0, 410, "settled already");
}

#[test]
fn unpairing_a_phone_tells_the_mac() {
    let h = hub("unpair", LONG);
    let _t = token(&h, "p1");
    h.server.remove_device("p1").unwrap();
    assert_eq!(*h.fake.removed.lock().unwrap(), vec!["p1".to_string()]);
}

/// A remove that fails leaves the phone paired, so its AI turn goes on:
/// the Mac isn't told it's gone (unpair-failure-said.md).
#[test]
fn a_failed_unpair_does_not_end_the_phones_turn() {
    let h = hub("unpair-fails", LONG);
    let _t = token(&h, "p1");
    let other = rusqlite::Connection::open(&h.path).unwrap();
    other.execute_batch("CREATE TRIGGER refuse_unpair BEFORE DELETE ON paired_devices BEGIN SELECT RAISE(ABORT, 'test: no delete'); END;").unwrap();
    assert!(h.server.remove_device("p1").is_err());
    assert!(h.fake.removed.lock().unwrap().is_empty(), "not told it's gone");
}

#[test]
fn a_turns_log_keeps_at_most_2_mb_of_text_then_says_so() {
    let log = TurnLog::new();
    let piece = "x".repeat(1 << 20);
    log.push(RelayEvent::Text(piece.clone()));
    log.push(RelayEvent::Text(piece.clone()));
    log.push(RelayEvent::Text("over".into()));
    log.push(RelayEvent::Tool { name: "→ write_note".into(), label: None });
    log.push(RelayEvent::Asked { id: 1 });
    log.push(RelayEvent::Done);
    log.push(RelayEvent::Text("after done".into()));
    let (list, done) = log.after(0, Duration::ZERO);
    let kinds: Vec<_> = list.iter().map(|(n, e)| (*n, std::mem::discriminant(e))).collect();
    assert_eq!(kinds.len(), 5, "{list:?}");
    assert_eq!(list[2], (3, RelayEvent::Truncated));
    assert_eq!(list[3], (4, RelayEvent::Asked { id: 1 }), "not text: still kept");
    assert_eq!(list[4], (5, RelayEvent::Done));
    assert!(done);
    assert_eq!(2 * piece.len(), LOG_MAX_BYTES);
}

/// The Mac's main thread, through a `Mailbox`, never answers: the hub
/// gives up after the deadline, and sync goes on.
#[test]
fn a_main_thread_that_never_answers_is_503_and_sync_goes_on() {
    struct Stuck(Mailbox<String, u64>, Duration);
    impl AiRelay for Stuck {
        fn provider(&self) -> Option<String> {
            Some("claude".into())
        }
        fn start(&self, _: &str, message: String, _: Option<String>, _: Option<PhoneLine>) -> Result<u64, StartError> {
            self.0.ask(message, self.1).map_err(|_| StartError::MacBusy)
        }
        fn stop(&self, _: &str, _: u64) -> Result<bool, MacBusy> {
            Err(MacBusy)
        }
        fn answer(&self, _: &str, _: u64, _: bool) -> Result<bool, MacBusy> {
            Err(MacBusy)
        }
        fn log(&self, _: &str, _: u64) -> Option<Arc<TurnLog>> {
            None
        }
        fn device_removed(&self, _: &str) {}
    }
    let (mailbox, letters) = Mailbox::new();
    let mut h = hub("stuck", LONG);
    drop(std::mem::replace(&mut h.server, {
        let dir = std::env::temp_dir().join(format!("lsa-relay-stuck2-{}-{}", std::process::id(), learning_skills_store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.db");
        let conn = open_at(&path).unwrap();
        log::enable_sync(&conn, None).unwrap();
        let mut o = Options::new(path.clone(), "Test Mac", "hub-1", &log::library_id(&conn));
        o.bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
        o.advertise = false;
        o.ai = Some(Arc::new(Stuck(mailbox, Duration::from_millis(300))));
        HubServer::start(o).unwrap()
    }));
    h.addr = format!("127.0.0.1:{}", h.server.port);
    let t = token(&h, "p1");
    let start = Instant::now();
    let (status, b) = call(&h, "POST", "/v1/ai/turns", Some(&t), Some(json!({ "message": "hi" })));
    assert_eq!((status, b["error"].as_str()), (503, Some("mac_busy")));
    assert!(start.elapsed() < Duration::from_secs(1), "gave up at its deadline");
    assert_eq!(call(&h, "GET", "/v1/changes?after=0", Some(&t), None).0, 200, "sync goes on");
    // The letter is still there, and late: the Mac must not act on it.
    let letter = letters.try_recv().expect("the question was sent");
    assert_eq!(letter.question, "hi");
    assert!(letter.late());
}

#[test]
fn a_mailbox_answer_in_time_is_used() {
    let (mailbox, letters) = Mailbox::<u32, u32>::new();
    std::thread::spawn(move || {
        let l = letters.recv_blocking().unwrap();
        assert!(!l.late());
        let q = l.question;
        l.answer(q * 2);
    });
    assert_eq!(mailbox.ask(21, Duration::from_secs(2)), Ok(42));
}
