//! A sync round holds the engine only between its network calls.

use super::*;
use crate::blocks_tests::{Mac, ids, pair, texts};
use learning_skills_hub::testing::FakeTransport;
use learning_skills_sync::{Change, Fetched, PullResult, PushResult};
use std::sync::mpsc;
use std::time::Duration;

type During = Box<dyn FnOnce() + Send>;

/// A hub that's slow to take a push (just become unreachable, say), and
/// can have something happen while a push is on the wire.
struct Slow {
    inner: FakeTransport,
    wait: Duration,
    during: Mutex<Option<During>>,
    on_the_wire: Mutex<Option<mpsc::Sender<()>>>,
    /// When set, the push stays on the wire until the test lets it go
    /// (or 10 s pass), in place of `wait`.
    gate: Mutex<Option<mpsc::Receiver<()>>>,
}

impl Slow {
    fn new(inner: FakeTransport, wait: Duration) -> Slow {
        Slow { inner, wait, during: Mutex::new(None), on_the_wire: Mutex::new(None), gate: Mutex::new(None) }
    }
}

impl Transport for Slow {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        if let Some(tx) = self.on_the_wire.lock().unwrap().take() {
            let _ = tx.send(());
        }
        if let Some(f) = self.during.lock().unwrap().take() {
            f();
        }
        match self.gate.lock().unwrap().take() {
            Some(gate) => {
                let _ = gate.recv_timeout(Duration::from_secs(10));
            }
            None => std::thread::sleep(self.wait),
        }
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.inner.get_asset(name, png_width)
    }
}

#[test]
fn a_save_during_a_slow_push_returns_at_once() {
    let (phone, mac, pt, uid) = pair();
    let phone = Arc::new(phone);
    let b = ids(&phone, &uid);
    phone.set_block_markdown(uid.clone(), b[0], "p1, before the sync".into(), None).unwrap();

    let (tx, on_the_wire) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let slow = Slow::new(FakeTransport::with_files(pt.hub.clone(), pt.files.clone()), Duration::ZERO);
    *slow.on_the_wire.lock().unwrap() = Some(tx);
    *slow.gate.lock().unwrap() = Some(gate);
    let round = {
        let phone = phone.clone();
        std::thread::spawn(move || phone.sync_via(&slow, true, 800))
    };
    on_the_wire.recv_timeout(Duration::from_secs(5)).expect("the push started");
    // The push stays on the wire until it's let go: an edit, a read and
    // a search all finish meanwhile. No clock: a busy machine makes them
    // slower, never wrong. One that waited for the push would wait for
    // the gate, and fail here after 10 s.
    let (done_tx, done) = mpsc::channel();
    let calls = {
        let (phone, uid, p3) = (phone.clone(), uid.clone(), b[2]);
        std::thread::spawn(move || {
            phone.set_block_markdown(uid.clone(), p3, "p3, during the push".into(), None).unwrap();
            phone.note(uid).unwrap();
            phone.search("during".into()).unwrap();
            let _ = done_tx.send(());
        })
    };
    let finished = done.recv_timeout(Duration::from_secs(10));
    assert!(!round.is_finished(), "the push was still on the wire");
    let _ = release.send(());
    assert!(finished.is_ok(), "the edit, read and search waited for the push");
    calls.join().unwrap();

    round.join().unwrap().unwrap();
    // The edit made meanwhile is pushed (this round or the next), and
    // nothing was lost.
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    let want = ["p1, before the sync", "p2", "p3, during the push", "p4", "p5", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want);
    assert_eq!(phone.pending().unwrap().count, 0);
}

/// A hub whose first pull stays on the wire until the test lets it go.
struct HeldPull {
    inner: FakeTransport,
    on_the_wire: Mutex<Option<mpsc::Sender<()>>>,
    gate: Mutex<Option<mpsc::Receiver<()>>>,
}

impl Transport for HeldPull {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        if let Some(tx) = self.on_the_wire.lock().unwrap().take() {
            let _ = tx.send(());
        }
        if let Some(gate) = self.gate.lock().unwrap().take() {
            let _ = gate.recv_timeout(Duration::from_secs(10));
        }
        self.inner.pull(after, limit)
    }
}

/// A start over (hub-went-back.md) reads the hub's whole log again: that
/// pull doesn't hold the engine either, and an edit made meanwhile goes
/// with what the device sends again.
#[test]
fn a_save_during_a_start_overs_pull_returns_at_once() {
    let (phone, mac, pt, uid) = pair();
    let phone = Arc::new(phone);
    let b = ids(&phone, &uid);
    // Another hub than the one it knew: the next round starts over.
    assert!(!phone.with(|s| Ok(learning_skills_sync::paired_with(&s.conn, "hub-first")?)).unwrap());
    assert!(phone.with(|s| Ok(learning_skills_sync::paired_with(&s.conn, "hub-another")?)).unwrap());
    let restating = |e: &Engine| e.with(|s| Ok(learning_skills_store::read_meta_in(&s.conn, log::META_RESTATING))).unwrap();
    assert_eq!(restating(&phone).as_deref(), Some("1"));

    let (tx, on_the_wire) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let held = HeldPull { inner: FakeTransport::with_files(pt.hub.clone(), pt.files.clone()), on_the_wire: Mutex::new(Some(tx)), gate: Mutex::new(Some(gate)) };
    let round = {
        let phone = phone.clone();
        std::thread::spawn(move || phone.sync_via(&held, true, 800))
    };
    on_the_wire.recv_timeout(Duration::from_secs(5)).expect("the pull started");
    let (done_tx, done) = mpsc::channel();
    let calls = {
        let (phone, uid, p3) = (phone.clone(), uid.clone(), b[2]);
        std::thread::spawn(move || {
            phone.set_block_markdown(uid.clone(), p3, "p3, during the start over".into(), None).unwrap();
            phone.note(uid).unwrap();
            phone.search("during".into()).unwrap();
            let _ = done_tx.send(());
        })
    };
    let finished = done.recv_timeout(Duration::from_secs(10));
    assert!(!round.is_finished(), "the pull was still on the wire");
    let _ = release.send(());
    assert!(finished.is_ok(), "the edit, read and search waited for the start over's pull");
    calls.join().unwrap();
    round.join().unwrap().unwrap();

    for _ in 0..2 {
        phone.sync_via(&pt, true, 800).unwrap();
    }
    mac.sync();
    let want = ["p1", "p2", "p3, during the start over", "p4", "p5", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    assert_eq!(mac.texts(&uid), want);
    assert_eq!(restating(&phone), None, "the start over finished");
}

#[test]
fn a_note_edited_here_while_its_push_is_on_the_wire_merges_with_what_is_pulled() {
    let (phone, mac, pt, uid) = pair();
    let phone = Arc::new(phone);
    let b = ids(&phone, &uid);
    // On the Mac: p5, already on the hub. Here: p1, about to be pushed.
    mac.edit(&uid, 4, "p5, Mac");
    mac.sync();
    phone.set_block_markdown(uid.clone(), b[0], "p1, phone".into(), None).unwrap();

    // While the push is on the wire (after the round read what to push),
    // p3 is edited here, from another thread.
    let slow = Slow::new(FakeTransport::with_files(pt.hub.clone(), pt.files.clone()), Duration::from_millis(100));
    let (edited_tx, edited) = mpsc::channel();
    {
        let (phone, uid, p3) = (phone.clone(), uid.clone(), b[2]);
        *slow.during.lock().unwrap() = Some(Box::new(move || {
            std::thread::spawn(move || {
                let r = phone.set_block_markdown(uid, p3, "p3, phone meanwhile".into(), None);
                let _ = edited_tx.send(r);
            });
            edited.recv_timeout(Duration::from_secs(1)).expect("the engine is free during a push").unwrap();
        }));
    }
    let r = phone.sync_via(&slow, true, 800).unwrap();
    assert_eq!(r.conflicts, 0);

    // The pulled p5 was applied over the note as it was by then: all
    // three edits are here, and on the Mac after the next round.
    let want = ["p1, phone", "p2", "p3, phone meanwhile", "p4", "p5, Mac", "p6"];
    assert_eq!(texts(&phone, &uid), want);
    phone.sync_via(&pt, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&uid), want);
    assert_eq!(phone.pending().unwrap().count, 0);
    let _: &Mac = &mac;
}

/// Refuses any push over 50 kB, as the hub refuses one over 2 MiB.
struct Small(FakeTransport);

impl Transport for Small {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        if changes.iter().map(|c| c.to_json().len()).sum::<usize>() > 50_000 {
            return Err(TransportError::TooBig("at most 2 MiB per push".into()));
        }
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.0.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.0.get_asset(name, png_width)
    }
}

#[test]
fn a_note_too_big_for_the_hub_is_named_with_its_title_and_goes_once_shorter() {
    let (phone, mac, pt, _) = pair();
    let n = phone.create_note(None, "Lecture dump".into()).unwrap();
    phone.set_markdown(n.clone(), "word ".repeat(30_000)).unwrap();
    let other = phone.create_note(None, "Small".into()).unwrap();
    phone.set_markdown(other.clone(), "small".into()).unwrap();
    let t = Small(pt);
    match phone.sync_via(&t, true, 800) {
        Err(EngineError::TooBig { title }) => assert_eq!(title, "Lecture dump"),
        r => panic!("{r:?}"),
    }
    mac.sync();
    assert_eq!(mac.texts(&other), ["small"], "the other note went anyway");
    phone.set_markdown(n.clone(), "the summary".into()).unwrap();
    phone.sync_via(&t, true, 800).unwrap();
    mac.sync();
    assert_eq!(mac.texts(&n), ["the summary"]);
}

/// A Mac's hub that answers one pairing request, noting whether the
/// engine's lock was free while the request was on the wire.
fn pairing_hub(engine: Arc<Engine>, status: &'static str, body: &'static str) -> (u16, mpsc::Receiver<(bool, String)>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 4096];
        // Head and the small JSON body.
        while !String::from_utf8_lossy(&req).contains("\"device_name\"") {
            let n = s.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            req.extend_from_slice(&buf[..n]);
        }
        let free = engine.state.try_lock().is_ok();
        let _ = tx.send((free, String::from_utf8_lossy(&req).into_owned()));
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nX-Protocol: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        s.write_all(answer.as_bytes()).unwrap();
    });
    (port, rx)
}

/// After a failed save (a full disk, say) the library in memory has
/// unsaved changes. A sync batch then reads the whole library, as before
/// the partial re-read, and doesn't panic, in a debug build either.
#[test]
fn a_batch_after_a_failed_save_reads_the_whole_library() {
    let (phone, mac, pt, uid) = pair();
    mac.edit(&uid, 0, "from the Mac");
    mac.sync();
    // As a failed save leaves it: changed in memory, not stored.
    phone
        .with(|s| {
            let id = s.id(&uid)?;
            s.lib.get_mut(id).unwrap().blocks[1].text.text = "not stored".into();
            s.lib.mark_dirty(id);
            Ok(())
        })
        .unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
    let t = texts(&phone, &uid);
    assert_eq!(t[0], "from the Mac");
    assert_ne!(t[1], "not stored", "read from the database: {t:?}");
    assert!(phone.with(|s| Ok(s.lib.is_clean())).unwrap());
}

#[test]
fn pairing_doesnt_hold_the_engine_while_it_asks_the_mac() {
    let e = Arc::new(crate::blocks_tests::engine("pair-lock"));
    let (port, seen) = pairing_hub(e.clone(), "200 OK", r#"{"token":"t-1","hub_id":"hub-1","library_id":"macs-lib"}"#);
    let r = e.pair("127.0.0.1".into(), port, "123456".into()).unwrap();
    let (free, req) = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(free, "the engine was held during the request");
    // It sent this device's id and name, and joined the Mac's library.
    let (device_id, lib) = e.with(|s| Ok((log::device_id(&s.conn), log::library_id(&s.conn)))).unwrap();
    assert!(req.contains(&device_id) && req.contains("\"Phone\""), "{req}");
    assert_eq!((r.token.as_str(), r.hub_id.as_str(), lib.as_str()), ("t-1", "hub-1", "macs-lib"));
    assert!(e.is_paired().unwrap());
}

#[test]
fn a_wrong_pairing_code_changes_nothing() {
    let e = Arc::new(crate::blocks_tests::engine("pair-wrong"));
    let (port, seen) = pairing_hub(e.clone(), "401 Unauthorized", r#"{"error":"unauthorized","message":"wrong code"}"#);
    let err = e.pair("127.0.0.1".into(), port, "000000".into()).unwrap_err();
    // A sentence to show as it is (the iPhone's ConnectView showed its own
    // in place of the old bare phrase; these are its words).
    assert!(matches!(&err, EngineError::Other { message } if message == WRONG_CODE), "{err:?}");
    assert_eq!(WRONG_CODE, "Wrong or expired code. Check your Mac, or ask it for a new one.");
    assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().0);
    assert!(!e.is_paired().unwrap());
}

/// "Use without a Mac", then pairing later: an iPhone with notes of its
/// own pairs with a Mac (through the real pairing and HTTP sync, against
/// an in-process hub) and keeps them, gets the Mac's, and the Mac gets
/// its. Nothing is deleted on either side.
#[test]
fn a_phone_used_without_a_mac_keeps_its_notes_when_it_pairs_later() {
    use crate::blocks_tests::engine;
    use learning_skills_net::{HubServer, Options};

    let titles = |e: &Engine| {
        let mut t: Vec<String> = e.tree().unwrap().into_iter().map(|r| r.title).collect();
        t.sort();
        t
    };

    // The Mac: its library, with one note; its hub serves that library
    // (as the desktop app does).
    let library = format!("lib-first-run-{}", std::process::id());
    let dir = std::env::temp_dir().join(format!("lsa-first-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mac_db = dir.join("library.db");
    let mac = Engine::open(mac_db.to_string_lossy().into_owned(), "Mac".into()).unwrap();
    mac.with(|s| Ok(log::enable_sync(&s.conn, Some(&library))?)).unwrap();
    let uid = mac.create_note(None, "SYNC TEST from the Mac".into()).unwrap();
    mac.set_markdown(uid, "Written on the Mac.".into()).unwrap();
    let mut o = Options::new(mac_db.clone(), "Test Mac", &format!("hub-first-run-{}", std::process::id()), &library);
    // This machine only: a listener on every interface asks macOS's
    // firewall, a dialog on the owner's screen, for each new test build.
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    // The desktop syncs its library into its own hub in-process
    // (src/phone.rs, `LocalTransport`).
    let mac_t = learning_skills_hub::LocalTransport { hub: server.hub() };
    mac.sync_via(&mac_t, true, 800).unwrap();

    // The phone: two notes, never paired.
    let phone = engine("phone-first-run");
    assert!(!phone.with(|s| Ok(log::enabled(&s.conn))).unwrap(), "a new phone library isn't syncing yet");
    for (title, text) in [("SYNC TEST phone one", "First on the phone."), ("SYNC TEST phone two", "Second on the phone.")] {
        let uid = phone.create_note(None, title.into()).unwrap();
        phone.set_markdown(uid, text.into()).unwrap();
    }

    // Pair with the code the Mac shows, then sync as the app does.
    let code = server.new_code();
    let paired = phone.pair("127.0.0.1".into(), server.port, code).unwrap();
    phone.sync_once("127.0.0.1".into(), server.port, paired.token, true, 800).unwrap();
    mac.sync_via(&mac_t, true, 800).unwrap();

    let all = ["SYNC TEST from the Mac", "SYNC TEST phone one", "SYNC TEST phone two"];
    assert_eq!(titles(&phone), all, "the phone keeps its notes and gets the Mac's");
    assert_eq!(titles(&mac), all, "the Mac gets the phone's notes, through the hub");
    for e in [&phone, &mac] {
        let texts: Vec<String> = e.tree().unwrap().into_iter().map(|r| e.markdown(r.uid).unwrap()).collect();
        for want in ["Written on the Mac.", "First on the phone.", "Second on the phone."] {
            assert!(texts.iter().any(|t| t.contains(want)), "{want:?} is missing: {texts:?}");
        }
    }
    drop(server);
    drop(mac);
    let _ = std::fs::remove_dir_all(&dir);
}

/// How long an edit can wait for the engine while a sync applies a big
/// batch (the iPhone saves on its main thread, so this is how long typing
/// could stall): 1,600 notes, as the owner's library, 500 of them changed
/// on the Mac. The round never holds the engine 20 ms at once: it applies
/// in chunks (`APPLY_CHUNK`) and reads again only the notes a chunk
/// changed. It measures the round's longest hold, which is the wait an
/// edit can meet; the edits' own times, printed, also count what else
/// runs on this machine. Measure on a quiet machine: under other builds'
/// load no wall-clock ceiling means anything. The guarantee itself, that
/// no hold applies more than `APPLY_CHUNK` changes, is tested without a
/// clock (`hub/tests/chunks.rs`). Timing needs a release build, so it's
/// ignored by plain `cargo test`. Run it with:
/// `cargo test -p learning_skills_engine --release --lib -- --ignored --nocapture an_edit_waits`
#[test]
#[ignore]
fn an_edit_waits_little_while_a_big_batch_is_applied() {
    use crate::blocks_tests::engine;
    use learning_skills_hub::testing::fake_hub;
    use std::time::Instant;

    let hub = fake_hub("lib-wait");
    let phone = engine("phone-wait");
    phone.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-wait"))?)).unwrap();
    let pt = FakeTransport::new(hub.clone());
    let uids: Vec<String> = (0..1600)
        .map(|i| {
            let uid = phone.create_note(None, format!("SYNC TEST note {i}")).unwrap();
            phone.set_markdown(uid.clone(), format!("Text {i}.\n\nMore text in note {i}, a second paragraph.")).unwrap();
            uid
        })
        .collect();
    phone.sync_via(&pt, true, 800).unwrap();
    let mac = Mac::new(&hub, "lib-wait");
    mac.sync();
    for uid in uids.iter().take(500) {
        mac.edit(uid, 0, "Changed on the Mac.");
    }
    mac.sync();

    phone.take_longest_hold();
    let phone = Arc::new(phone);
    let open = uids[1599].clone();
    let syncing = phone.clone();
    let round = std::thread::spawn(move || {
        let start = Instant::now();
        let r = syncing.sync_via(&pt, true, 800).unwrap();
        (start.elapsed(), r.pulled)
    });
    let (mut worst, mut n) = (Duration::ZERO, 0u32);
    while !round.is_finished() {
        let start = Instant::now();
        phone.set_markdown(open.clone(), format!("Typed {n}.")).unwrap();
        worst = worst.max(start.elapsed());
        n += 1;
    }
    let (took, pulled) = round.join().unwrap();
    let held = phone.take_longest_hold();
    println!("sync round {took:?}, {pulled} pulled; the engine held at most {held:?}; {n} edits meanwhile, the slowest took {worst:?}");
    assert!(pulled >= 500);
    assert!(held < Duration::from_millis(20), "the round held the engine {held:?} at once");
}

/// Pinned to the Mac's key (by hand until the QR pairing), the engine
/// syncs only over TLS to that key: another key stops the round with
/// nothing sent, and a damaged record of the pin never falls back to
/// plain HTTP.
#[test]
fn a_pinned_engine_syncs_only_over_tls_to_that_key() {
    use learning_skills_net::tls::IDENTITY_CHANGED;
    use learning_skills_net::{HubServer, Options, Pin, TlsOptions};
    let dir = std::env::temp_dir().join(format!("lsa-engine-pinned-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path.clone(), "Test Mac", "hub-engine-pinned", &log::library_id(&conn));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    let server = HubServer::start(o).unwrap();
    let (host, tls_port) = ("127.0.0.1".to_string(), server.tls_port.unwrap());
    let on_hub = || server.hub().lock().unwrap().pull_rows(None, 100).unwrap().0.len();

    let phone = crate::blocks_tests::engine("phone-pinned");
    let p = phone.pair(host.clone(), server.port, server.new_code()).unwrap();
    phone.create_note(None, "SYNC TEST pinned".into()).unwrap();
    let waiting = phone.pending().unwrap().count;
    assert!(waiting > 0);

    phone.pin_hub_for_tests(&Pin([9; 32]), tls_port);
    let e = phone.sync_once(host.clone(), server.port, p.token.clone(), true, 800).unwrap_err();
    assert!(matches!(e, EngineError::MacKeyChanged), "{e:?}");
    assert_eq!(e.to_string(), IDENTITY_CHANGED);
    assert_eq!(phone.pending().unwrap().count, waiting, "nothing marked pushed");
    assert_eq!(on_hub(), 0, "nothing reached the hub");

    phone.pin_hub_for_tests(&server.pin.unwrap(), tls_port);
    phone.sync_once(host.clone(), server.port, p.token.clone(), true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
    let pushed = on_hub();
    assert!(pushed > 0);

    // A damaged record: refused, not sent over the HTTP port instead.
    phone.with(|s| Ok(write_meta_in(&s.conn, META_HUB_PIN, "not a pin")?)).unwrap();
    phone.create_note(None, "SYNC TEST pinned 2".into()).unwrap();
    let e = phone.sync_once(host, server.port, p.token, true, 800).unwrap_err();
    assert!(matches!(&e, EngineError::Other { message } if message.contains("damaged")), "{e:?}");
    assert_eq!(on_hub(), pushed);
}

/// Paired again with a 6-digit code (a new Mac, or its keys reset): the
/// pin, TLS port and pending token of the old pairing are dropped, so the
/// phone syncs, not "MacKeyChanged" on every sync.
#[test]
fn a_six_digit_re_pair_drops_the_old_pin() {
    let server = tls_hub("repair");
    let phone = crate::blocks_tests::engine("phone-repair");
    phone.pin_hub_for_tests(&learning_skills_net::Pin([9; 32]), 1);
    phone.with(|s| Ok(write_meta_in(&s.conn, META_HUB_NEXT_TOKEN, "an old next token")?)).unwrap();
    let p = phone.pair("127.0.0.1".into(), server.port, server.new_code()).unwrap();
    assert_eq!(phone.with(|s| hub_pin(&s.conn)).unwrap(), None, "the old pin was kept");
    assert_eq!(phone.with(|s| Ok(learning_skills_store::read_meta_in(&s.conn, META_HUB_NEXT_TOKEN))).unwrap().unwrap_or_default(), "");
    phone.create_note(None, "SYNC TEST after a re-pair".into()).unwrap();
    phone.sync_once("127.0.0.1".into(), server.port, p.token, true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
}

/// A Mac's hub with TLS, its hub id a UUID as the app's are.
fn tls_hub(name: &str) -> learning_skills_net::HubServer {
    use learning_skills_net::{HubServer, Options, TlsOptions};
    let dir = std::env::temp_dir().join(format!("lsa-engine-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", &log::new_uid(), &log::library_id(&conn));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    o.tls = Some(TlsOptions::new(dir.join("hub-key.der")));
    HubServer::start(o).unwrap()
}

#[test]
fn pairing_by_link_pins_the_mac_and_syncs_over_tls() {
    let server = tls_hub("link");
    let (link, _) = server.new_pair_link("127.0.0.1").unwrap();
    let phone = crate::blocks_tests::engine("phone-link");

    // Read first, without the network: "Pair with Test Mac?"
    let info = phone.pairing_link_info(link.clone()).unwrap();
    assert_eq!(info.hub_name, "Test Mac");
    assert!(info.seconds_left > 300 && info.seconds_left <= 360, "{}", info.seconds_left);
    assert!(!phone.is_paired().unwrap());

    let r = phone.pair_with_link(link.clone()).unwrap();
    assert_eq!((r.hub_name.as_str(), r.host.as_str(), r.port), ("Test Mac", "127.0.0.1", server.tls_port.unwrap()));
    assert!(phone.is_paired().unwrap());
    assert_eq!(phone.with(|s| hub_pin(&s.conn)).unwrap(), Some((server.pin.unwrap(), server.tls_port.unwrap())), "the Mac's key is pinned");
    phone.create_note(None, "SYNC TEST by link".into()).unwrap();
    // The HTTP port given (as Bonjour finds it): the pin sends it over TLS.
    phone.sync_once(r.host.clone(), server.port, r.token.clone(), true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
    assert!(!server.hub().lock().unwrap().pull_rows(None, 10).unwrap().0.is_empty());

    // The same code again: used.
    let again = crate::blocks_tests::engine("phone-link-2");
    assert!(matches!(again.pair_with_link(link), Err(EngineError::CodeExpired)));
    assert!(!again.is_paired().unwrap());
}

#[test]
fn a_code_that_isnt_ours_or_is_old_is_said_plainly() {
    let phone = crate::blocks_tests::engine("phone-badcode");
    for s in ["https://example.com", "WIFI:S:home;;", "robora://pack/0123456789abcdef"] {
        let e = phone.pairing_link_info(s.into()).unwrap_err();
        assert!(matches!(&e, EngineError::NotOurCode { message } if message == "This isn't a Robora pairing code."), "{s}: {e:?}");
        assert!(matches!(phone.pair_with_link(s.into()), Err(EngineError::NotOurCode { .. })));
    }
    let server = tls_hub("old");
    let (link, _) = server.new_pair_link("127.0.0.1").unwrap();
    let mut l = learning_skills_net::PairLink::parse(&link, unix_now()).unwrap();
    l.expires = unix_now() - 120;
    assert!(matches!(phone.pairing_link_info(l.to_link()), Err(EngineError::CodeExpired)));
    assert!(matches!(phone.pair_with_link(l.to_link()), Err(EngineError::CodeExpired)));
    // A code from a newer version says so, not the sync's "update this
    // app to keep syncing".
    for e in [phone.pairing_link_info(link.replacen("v=1", "v=2", 1)).unwrap_err(), phone.pair_with_link(link.replacen("v=1", "v=2", 1)).unwrap_err()] {
        assert!(matches!(&e, EngineError::NotOurCode { message } if message == "This pairing code is from a newer version. Update Robora on this device."), "{e:?}");
    }
    assert!(!phone.is_paired().unwrap());
}

#[test]
fn a_code_pointing_at_another_key_pins_nothing() {
    let real = tls_hub("real");
    let imitator = tls_hub("imitator");
    let (link, _) = real.new_pair_link("127.0.0.1").unwrap();
    let mut l = learning_skills_net::PairLink::parse(&link, unix_now()).unwrap();
    l.port = imitator.tls_port.unwrap();
    let phone = crate::blocks_tests::engine("phone-imitated");
    let e = phone.pair_with_link(l.to_link()).unwrap_err();
    assert!(matches!(e, EngineError::MacKeyChanged), "{e:?}");
    assert!(!phone.is_paired().unwrap());
    assert!(phone.with(|s| hub_pin(&s.conn)).unwrap().is_none(), "nothing pinned");
}

#[test]
fn pairing_by_link_doesnt_hold_the_engine_while_it_waits() {
    // A "Mac" that takes the connection and says nothing.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let server = tls_hub("silent");
    let (link, _) = server.new_pair_link("127.0.0.1").unwrap();
    let mut l = learning_skills_net::PairLink::parse(&link, unix_now()).unwrap();
    l.port = port;
    let phone = Arc::new(crate::blocks_tests::engine("phone-silent"));
    let pairing = {
        let (phone, link) = (phone.clone(), l.to_link());
        std::thread::spawn(move || phone.pair_with_link(link))
    };
    let (conn, _) = silent.accept().unwrap();
    // While it waits, the notes are usable at once.
    let start = std::time::Instant::now();
    phone.create_note(None, "SYNC TEST while pairing".into()).unwrap();
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
    drop(conn);
    assert!(pairing.join().unwrap().is_err());
    assert!(!phone.is_paired().unwrap());
}

/// A note changed on the Mac and synced to the phone becomes the phone's
/// most recent note (what the app opens at launch).
#[test]
fn a_note_changed_by_sync_is_the_most_recent() {
    use crate::blocks_tests::engine;
    use learning_skills_net::{HubServer, Options};

    let library = format!("lib-recent-{}", std::process::id());
    let dir = std::env::temp_dir().join(format!("lsa-recent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mac_db = dir.join("library.db");
    let mac = Engine::open(mac_db.to_string_lossy().into_owned(), "Mac".into()).unwrap();
    mac.with(|s| Ok(log::enable_sync(&s.conn, Some(&library))?)).unwrap();
    let from_mac = mac.create_note(None, "SYNC TEST from the Mac".into()).unwrap();
    let mut o = Options::new(mac_db.clone(), "Test Mac", &format!("hub-recent-{}", std::process::id()), &library);
    // This machine only: a listener on every interface asks macOS's
    // firewall, a dialog on the owner's screen, for each new test build.
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    let mac_t = learning_skills_hub::LocalTransport { hub: server.hub() };
    mac.sync_via(&mac_t, true, 800).unwrap();

    let phone = engine("phone-recent");
    let paired = phone.pair("127.0.0.1".into(), server.port, server.new_code()).unwrap();
    phone.sync_once("127.0.0.1".into(), server.port, paired.token.clone(), true, 800).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let on_phone = phone.create_note(None, "SYNC TEST on the phone".into()).unwrap();
    assert_eq!(phone.most_recent_note().unwrap().as_deref(), Some(on_phone.as_str()));

    std::thread::sleep(std::time::Duration::from_millis(1100));
    mac.set_markdown(from_mac.clone(), "Changed on the Mac.".into()).unwrap();
    mac.sync_via(&mac_t, true, 800).unwrap();
    phone.sync_once("127.0.0.1".into(), server.port, paired.token, true, 800).unwrap();
    assert!(phone.markdown(from_mac.clone()).unwrap().contains("Changed on the Mac."));
    assert_eq!(phone.most_recent_note().unwrap().as_deref(), Some(from_mac.as_str()), "the synced change counts");

    drop(server);
    drop(mac);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A hub that refuses every picture while `refuse` is set, as too big.
struct Refusing<'a> {
    inner: &'a FakeTransport,
    refuse: std::sync::atomic::AtomicBool,
}

impl Transport for Refusing<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        if self.refuse.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(TransportError::TooBig("at most 25 MiB".into()));
        }
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.inner.get_asset(name, png_width)
    }
}

/// A recording made here: its file in `audio/`, recorded, its block in
/// note `uid`.
fn record(phone: &Engine, uid: &str, name: &str) {
    phone
        .with(|s| {
            let audio = s.db_path.parent().unwrap().join("audio");
            std::fs::create_dir_all(&audio).unwrap();
            std::fs::write(audio.join(name), include_bytes!("../../store/src/testdata/tiny.m4a")).unwrap();
            learning_skills_store::assets::record_added(&s.conn, name).unwrap();
            let id = s.id(uid)?;
            let b = learning_skills_core::Block::new(
                learning_skills_core::BlockId(learning_skills_core::block::random_block_id()),
                learning_skills_core::BlockKind::Audio { src: name.into(), duration_s: 1. },
            );
            s.lib.get_mut(id).unwrap().blocks.push(b);
            s.lib.mark_dirty(id);
            s.save()
        })
        .unwrap();
}

/// A recording goes only to a hub whose hello says it takes them; the
/// hello is asked only when a recording is waiting.
#[test]
fn a_recording_goes_only_to_a_hub_that_takes_it() {
    let (phone, _mac, pt, uid) = pair();
    phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!(pt.recordings_asked.get(), 0, "nothing waiting: no hello");
    record(&phone, &uid, "talk.m4a");
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!((r.pictures_up, r.pictures_failed), (0, 0));
    assert_eq!(pt.recordings_asked.get(), 1);
    assert!(!pt.files.lock().unwrap().contains_key("talk.m4a"));
    pt.recordings.set(true);
    let r = phone.sync_via(&pt, true, 800).unwrap();
    assert_eq!((r.pictures_up, r.pictures_failed), (1, 0));
    assert!(pt.files.lock().unwrap().contains_key("talk.m4a"));
}

/// A recording the hub refuses is said as a recording, not a picture.
#[test]
fn a_refused_recording_is_said_as_a_recording() {
    let (phone, _mac, pt, uid) = pair();
    pt.recordings.set(true);
    record(&phone, &uid, "bad.m4a");
    let t = RefusingWith { inner: &pt, error: TransportError::Permanent(learning_skills_sync::files::REFUSED_NOT_A_PICTURE.into()) };
    phone.sync_via(&t, true, 800).unwrap();
    let failed = phone.picture_failures().unwrap();
    assert_eq!(failed.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), ["This file isn't a recording this app can play."]);
    let big = crate::picture_reason(&learning_skills_sync::files::PictureProblem::TooBig { size: 210 << 20, limit: 200 << 20 });
    assert_eq!(big, "Too big: 210 MB. The limit is 200 MB.");
}

#[test]
fn a_refused_picture_is_reported_with_its_note_and_reason_until_it_goes_through() {
    let (phone, _mac, pt, uid) = pair();
    let title = phone.tree().unwrap().into_iter().find(|n| n.uid == uid).unwrap().title;
    let mut picture = learning_skills_hub::testing::TINY_PNG.to_vec();
    picture.extend_from_slice(&[7; 4]);
    phone.add_picture(uid.clone(), None, picture, "png".into(), Some("IMG_1".into())).unwrap();
    let name = phone.with(|s| Ok(learning_skills_store::assets::to_push(&s.conn)?)).unwrap().remove(0).name;
    let t = Refusing { inner: &pt, refuse: true.into() };

    let r = phone.sync_via(&t, true, 800).unwrap();
    assert_eq!((r.pictures_up, r.pictures_failed), (0, 1));
    let failed = phone.picture_failures().unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].name, name);
    // The hub's limit wasn't in its words: this device's own (the same).
    assert_eq!(failed[0].reason, format!("Too big: 1 KB. The limit is {} MB.", learning_skills_store::assets::MAX_BYTES >> 20));
    assert_eq!((failed[0].note_uid.as_deref(), failed[0].note_title.as_deref()), (Some(uid.as_str()), Some(title.as_str())));
    // Still refused next round: still listed, once.
    assert_eq!(phone.sync_via(&t, true, 800).unwrap().pictures_failed, 1);
    assert_eq!(phone.picture_failures().unwrap().len(), 1);
    // It goes through: it leaves the list.
    t.refuse.store(false, std::sync::atomic::Ordering::SeqCst);
    let r = phone.sync_via(&t, true, 800).unwrap();
    assert_eq!((r.pictures_up, r.pictures_failed), (1, 0));
    assert!(phone.picture_failures().unwrap().is_empty());
}

#[test]
fn an_expired_code_is_said_in_the_approved_words() {
    assert_eq!(EngineError::CodeExpired.to_string(), "This code has expired. Show a new code on your Mac, then try again.");
}

/// A hub that refuses every picture with `error`.
struct RefusingWith<'a> {
    inner: &'a FakeTransport,
    error: TransportError,
}

impl Transport for RefusingWith<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, _name: &str, _bytes: &[u8], _sha256: &str) -> Result<(), TransportError> {
        Err(self.error.clone())
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.inner.get_asset(name, png_width)
    }
    fn takes_recordings(&self) -> Result<bool, TransportError> {
        self.inner.takes_recordings()
    }
}

/// A picture damaged on this device (not what was recorded) is said so.
#[test]
fn a_damaged_picture_is_said_in_plain_words() {
    assert_eq!(crate::picture_reason(&learning_skills_sync::files::PictureProblem::Damaged), "A picture on this device changed or is damaged, so it wasn't sent.");
}

/// Why a picture couldn't sync, in the approved words: sizes from the
/// file and the hub's limit, and never the hub's own text.
#[test]
fn a_refused_picture_is_said_in_plain_words_never_the_hub_s() {
    use learning_skills_sync::files::{REFUSED_CHANGED, REFUSED_NOT_A_PICTURE};
    let cases = [
        (TransportError::TooBig("at most 1000 bytes".into()), "Too big: 3 KB. The limit is 1 KB."),
        (TransportError::Permanent(REFUSED_NOT_A_PICTURE.into()), "This file isn't a picture."),
        (TransportError::Permanent(REFUSED_CHANGED.into()), "The file changed while it was sending. It will try again."),
        (TransportError::Permanent("raw hub text: disk quota xyz".into()), "It couldn't be sent. It will try again."),
    ];
    for (error, want) in cases {
        let (phone, _mac, pt, uid) = pair();
        let mut picture = learning_skills_hub::testing::TINY_PNG.to_vec();
        picture.extend_from_slice(&[7; 3000]);
        phone.add_picture(uid.clone(), None, picture, "png".into(), Some("IMG_2".into())).unwrap();
        phone.sync_via(&RefusingWith { inner: &pt, error: error.clone() }, true, 800).unwrap();
        let failed = phone.picture_failures().unwrap();
        assert_eq!(failed.len(), 1, "{error:?}");
        assert_eq!(failed[0].reason, want, "{error:?}");
        assert!(!failed[0].reason.contains("raw hub text") && !failed[0].reason.contains("at most"), "{}", failed[0].reason);
    }
}

#[test]
fn picture_sizes_read_as_megabytes_with_the_limit() {
    use learning_skills_sync::files::PictureProblem;
    const MIB: u64 = 1 << 20;
    let r = |size, limit| crate::picture_reason(&PictureProblem::TooBig { size, limit });
    assert_eq!(r(31 * MIB, 25 * MIB), "Too big: 31 MB. The limit is 25 MB.");
    assert_eq!(r(31 * MIB + MIB / 3, 25 * MIB), "Too big: 31 MB. The limit is 25 MB.");
    // Never "25 MB, the limit is 25 MB": one decimal then.
    assert_eq!(r(25 * MIB + MIB / 5, 25 * MIB), "Too big: 25.2 MB. The limit is 25 MB.");
    assert_eq!(r(MIB * 3 / 2, MIB), "Too big: 1.5 MB. The limit is 1 MB.");
    assert_eq!(r(3000, 1000), "Too big: 3 KB. The limit is 1 KB.");
}

/// A phone paired with the 6 digits over HTTP (as the owner's are today),
/// with notes waiting: its engine and token.
fn paired_over_http(server: &learning_skills_net::HubServer, name: &str) -> (Engine, String) {
    let phone = crate::blocks_tests::engine(name);
    let p = phone.pair("127.0.0.1".into(), server.port, server.new_code()).unwrap();
    (phone, p.token)
}

#[test]
fn a_device_paired_over_http_upgrades_with_no_code_and_loses_nothing() {
    let server = tls_hub("upgrade");
    let (phone, old) = paired_over_http(&server, "phone-upgrade");
    let host = "127.0.0.1".to_string();
    // Notes waiting from before the upgrade.
    for i in 0..3 {
        phone.create_note(None, format!("SYNC TEST waiting {i}")).unwrap();
    }
    let waiting = phone.pending().unwrap().count;

    let new = phone.upgrade_to_tls(host.clone(), server.port, old.clone()).unwrap().expect("upgraded");
    assert_eq!(phone.with(|s| hub_pin(&s.conn)).unwrap(), Some((server.pin.unwrap(), server.tls_port.unwrap())));
    assert_eq!(phone.pending().unwrap().count, waiting, "nothing sent or marked yet");

    let pending_token = |p: &Engine| p.with(|s| Ok(learning_skills_store::read_meta_in(&s.conn, META_HUB_NEXT_TOKEN).filter(|h| !h.is_empty()))).unwrap();
    assert_eq!(pending_token(&phone), Some(learning_skills_net::token_hash(&new)), "its hash, never the token");
    let r = phone.sync_once(host.clone(), server.port, new.clone(), true, 800).unwrap();
    assert_eq!(pending_token(&phone), None, "used: forgotten");
    assert_eq!(phone.pending().unwrap().count, 0);
    assert_eq!(r.pushed, waiting, "each waiting change once");
    let on_hub = server.hub().lock().unwrap().pull_rows(None, 100).unwrap().0.len();
    assert_eq!(on_hub as u32, waiting, "none lost or doubled");
    // Done: nothing more to upgrade, and the old token is gone.
    assert_eq!(phone.upgrade_to_tls(host.clone(), server.port, new.clone()).unwrap(), None);
    assert!(matches!(phone.sync_once(host, server.port, old, true, 800), Err(EngineError::Unauthorized)));
}

#[test]
fn an_app_that_dies_before_saving_the_new_token_still_syncs_then_rotates_again_cleanly() {
    let server = tls_hub("lost-token");
    let (phone, old) = paired_over_http(&server, "phone-lost");
    let host = "127.0.0.1".to_string();
    // Rotated, then the app quits before the Keychain has the new token.
    let lost = phone.upgrade_to_tls(host.clone(), server.port, old.clone()).unwrap().unwrap();
    phone.create_note(None, "SYNC TEST after a crash".into()).unwrap();
    // Next launch: still the old token. It syncs, over TLS.
    phone.sync_once(host.clone(), server.port, old.clone(), true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
    // And the upgrade, asked again, rotates again.
    let again = phone.upgrade_to_tls(host.clone(), server.port, old.clone()).unwrap().expect("another token");
    assert_ne!(again, lost);
    phone.sync_once(host.clone(), server.port, again.clone(), true, 800).unwrap();
    assert_eq!(phone.upgrade_to_tls(host.clone(), server.port, again.clone()).unwrap(), None, "done");
    for t in [old, lost] {
        assert!(matches!(phone.sync_once(host.clone(), server.port, t, true, 800), Err(EngineError::Unauthorized)));
    }
}

#[test]
fn a_hub_without_tls_leaves_the_device_as_it_is() {
    use learning_skills_net::{HubServer, Options};
    let dir = std::env::temp_dir().join(format!("lsa-engine-notls-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let mut o = Options::new(path, "Test Mac", &log::new_uid(), &log::library_id(&conn));
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    let server = HubServer::start(o).unwrap();
    let (phone, token) = paired_over_http(&server, "phone-notls");
    assert_eq!(phone.upgrade_to_tls("127.0.0.1".into(), server.port, token.clone()).unwrap(), None);
    assert!(phone.with(|s| hub_pin(&s.conn)).unwrap().is_none());
    phone.create_note(None, "SYNC TEST plain".into()).unwrap();
    phone.sync_once("127.0.0.1".into(), server.port, token, true, 800).unwrap();
}

#[test]
fn the_upgrade_doesnt_hold_the_engine_while_it_waits() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let phone = Arc::new(crate::blocks_tests::engine("phone-up-silent"));
    let upgrading = {
        let phone = phone.clone();
        std::thread::spawn(move || phone.upgrade_to_tls("127.0.0.1".into(), port, "token".into()))
    };
    let (conn, _) = silent.accept().unwrap();
    let start = std::time::Instant::now();
    phone.create_note(None, "SYNC TEST while upgrading".into()).unwrap();
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
    drop(conn);
    assert!(upgrading.join().unwrap().is_err());
}

/// A full disk on the phone is said in one plain sentence, not SQLite's
/// words; the next round, with space, goes on.
#[test]
fn a_full_disk_is_said_plainly_on_the_phone() {
    let (phone, mac, pt, _uid) = pair();
    for n in 0..20 {
        mac_note(&mac, n);
    }
    mac.sync();
    phone
        .with(|s| {
            s.conn.execute_batch("VACUUM")?;
            let pages: i64 = s.conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            let _: i64 = s.conn.query_row(&format!("PRAGMA max_page_count = {pages}"), [], |r| r.get(0))?;
            Ok(())
        })
        .unwrap();
    match phone.sync_via(&pt, true, 800) {
        Err(EngineError::Other { message }) => assert_eq!(message, crate::DISK_FULL),
        other => panic!("{other:?}"),
    }
    phone.with(|s| Ok(s.conn.query_row("PRAGMA max_page_count = 1073741823", [], |r| r.get::<_, i64>(0))?)).unwrap();
    phone.sync_via(&pt, true, 800).unwrap();
}

/// A picture the phone has no space to write: the same sentence, after
/// the notes went.
#[test]
fn a_picture_with_no_space_for_it_says_the_disk_is_full() {
    let hub = learning_skills_hub::testing::fake_hub("lib-p");
    let files = learning_skills_hub::testing::FakeFiles::default();
    let name = "0123456789ab.png";
    files.lock().unwrap().insert(name.into(), learning_skills_hub::testing::TINY_PNG.to_vec());
    let mac = Mac::new(&hub, "lib-p");
    let uid = mac_note(&mac, 0);
    mac.with_picture(&uid, name);
    mac.sync();
    let phone = crate::blocks_tests::engine("phone-pic");
    phone.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-p"))?)).unwrap();
    let pt = FakeTransport::with_files(hub.clone(), files.clone());
    FULL_FOR_TESTS.with(|f| f.set(true));
    let r = phone.sync_via(&pt, true, 800);
    FULL_FOR_TESTS.with(|f| f.set(false));
    match r {
        Err(EngineError::Other { message }) => assert_eq!(message, crate::DISK_FULL),
        other => panic!("{other:?}"),
    }
    assert!(phone.with(|s| Ok(s.id(&uid).is_ok())).unwrap(), "the notes went");
    phone.sync_via(&pt, true, 800).unwrap();
}

/// A download that failed for its own reason says "downloaded".
#[test]
fn a_failed_download_is_said_as_a_download() {
    let p = learning_skills_sync::files::PictureProblem::NotDownloaded("bad hash".into());
    assert_eq!(crate::picture_reason(&p), "It couldn't be downloaded. It will try again.");
}

fn mac_note(mac: &Mac, n: usize) -> String {
    let body = (0..40).map(|i| format!("Paragraph {i} of note {n}: {}", "words ".repeat(30))).collect::<Vec<_>>().join("\n\n");
    mac.create(&format!("Note {n}"), &body)
}

/// A hub whose disk is full while `full` is set: every write refused with
/// `HubDiskFull`, as the client reads the Mac's 500 "the hub's disk is
/// full" (hub-disk-full.md).
struct Full<'a> {
    inner: &'a FakeTransport,
    full: std::sync::atomic::AtomicBool,
    /// Only picture uploads meet the full disk.
    pictures_only: bool,
}

impl Full<'_> {
    fn check(&self) -> Result<(), TransportError> {
        if self.full.load(std::sync::atomic::Ordering::SeqCst) { Err(TransportError::HubDiskFull(None)) } else { Ok(()) }
    }
}

impl Transport for Full<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        if !self.pictures_only {
            self.check()?;
        }
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.check()?;
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.inner.get_asset(name, png_width)
    }
}

fn unsent(e: &Engine) -> usize {
    e.with(|s| Ok(learning_skills_store::log::pending(&s.conn)?.iter().filter(|(_, _, pushed)| !pushed).count())).unwrap()
}

/// The Mac's disk full: the round stops in the Mac's words (not "busy",
/// not "your disk"), nothing is marked sent, and it all goes once there's
/// space.
#[test]
fn the_macs_full_disk_stops_the_round_in_its_own_words_and_keeps_everything() {
    let (phone, _mac, pt, uid) = pair();
    phone.rename(uid.clone(), "SYNC TEST full disk".into()).unwrap();
    let waiting = unsent(&phone);
    assert!(waiting > 0);
    let t = Full { inner: &pt, full: true.into(), pictures_only: false };
    for _ in 0..2 {
        let err = phone.sync_via(&t, true, 800).unwrap_err();
        assert!(matches!(&err, EngineError::Other { message } if message == MAC_DISK_FULL), "{err:?}");
        assert_eq!(unsent(&phone), waiting, "nothing marked sent");
    }
    assert_eq!(MAC_DISK_FULL, "Your Mac\u{2019}s disk is full, so syncing stopped. Nothing was lost: your changes are kept here, and syncing goes on once the Mac has space.");
    t.full.store(false, std::sync::atomic::Ordering::SeqCst);
    phone.sync_via(&t, true, 800).unwrap();
    assert_eq!(unsent(&phone), 0);
}

/// A picture refused for the Mac's full disk isn't that picture's fault:
/// not listed as failed, and sent once there's space.
#[test]
fn a_picture_the_macs_full_disk_refused_isnt_listed_as_failed() {
    let (phone, _mac, pt, uid) = pair();
    phone.sync_via(&pt, true, 800).unwrap();
    let mut picture = learning_skills_hub::testing::TINY_PNG.to_vec();
    picture.extend_from_slice(&[9; 8]);
    phone.add_picture(uid, None, picture, "png".into(), Some("IMG_full".into())).unwrap();
    let t = Full { inner: &pt, full: true.into(), pictures_only: true };
    let err = phone.sync_via(&t, true, 800).unwrap_err();
    assert!(matches!(&err, EngineError::Other { message } if message == MAC_DISK_FULL), "{err:?}");
    assert!(phone.picture_failures().unwrap().is_empty(), "not the picture's problem");
    t.full.store(false, std::sync::atomic::Ordering::SeqCst);
    let r = phone.sync_via(&t, true, 800).unwrap();
    assert_eq!((r.pictures_up, r.pictures_failed), (1, 0));
}

/// A recording's block as the phone shows it: waiting while its file
/// isn't here ("Waiting for Wi-Fi" after a round off Wi-Fi, where no file
/// comes down; else "On the way"), then playable from `audio/`. A block
/// from an older Mac names its file by an absolute path there: found here
/// by its file name, never by that path.
#[test]
fn a_recording_is_playable_once_its_file_is_here_and_says_why_it_waits() {
    let (phone, _mac, pt, uid) = pair();
    let audio = phone.with(|s| Ok(s.db_path.parent().unwrap().join("audio"))).unwrap();
    phone
        .with(|s| {
            let id = s.id(&uid)?;
            for (n, src) in ["talk.m4a", "/Users/someone/Library/Application Support/x/audio/old.m4a"].iter().enumerate() {
                let b = learning_skills_core::Block::new(learning_skills_core::BlockId(900 + n as u64), learning_skills_core::BlockKind::Audio { src: (*src).into(), duration_s: 61.5 });
                s.lib.get_mut(id).unwrap().blocks.push(b);
            }
            s.lib.mark_dirty(id);
            s.save()
        })
        .unwrap();
    let shown = |e: &Engine| -> Vec<BlockKindView> { e.note(uid.clone()).unwrap().blocks.into_iter().map(|b| b.kind).filter(|k| matches!(k, BlockKindView::Recording { .. })).collect() };
    let rec = |file: Option<std::path::PathBuf>, waiting: Option<&str>| BlockKindView::Recording { name: "Recording".into(), duration_s: 61.5, file: file.map(|p| p.to_string_lossy().into_owned()), waiting: waiting.map(str::to_string) };
    assert_eq!(shown(&phone), [rec(None, Some(crate::RECORDING_ON_THE_WAY)), rec(None, Some(crate::RECORDING_ON_THE_WAY))]);
    phone.sync_via(&pt, false, 800).unwrap();
    assert_eq!(shown(&phone), [rec(None, Some(crate::RECORDING_WAITS_FOR_WIFI)), rec(None, Some(crate::RECORDING_WAITS_FOR_WIFI))]);
    std::fs::create_dir_all(&audio).unwrap();
    for name in ["talk.m4a", "old.m4a"] {
        std::fs::write(audio.join(name), include_bytes!("../../store/src/testdata/tiny.m4a")).unwrap();
    }
    let real = audio.canonicalize().unwrap();
    assert_eq!(shown(&phone), [rec(Some(real.join("talk.m4a")), None), rec(Some(real.join("old.m4a")), None)]);
    phone.sync_via(&pt, true, 800).unwrap();
    std::fs::remove_file(audio.join("old.m4a")).unwrap();
    assert_eq!(shown(&phone)[1], rec(None, Some(crate::RECORDING_ON_THE_WAY)), "on Wi-Fi again: on the way");
}

/// One Mac's hub, restartable on the same ports and key file: with TLS,
/// or on HTTP alone (its Keychain said no).
struct RestartableMac {
    dir: std::path::PathBuf,
    path: std::path::PathBuf,
    library_id: String,
    http_port: u16,
    tls_port: u16,
}

impl RestartableMac {
    fn new(name: &str) -> RestartableMac {
        let dir = std::env::temp_dir().join(format!("lsa-engine-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.db");
        let conn = open_at(&path).unwrap();
        log::enable_sync(&conn, None).unwrap();
        RestartableMac { dir, path, library_id: log::library_id(&conn), http_port: 0, tls_port: 0 }
    }

    fn start(&mut self, tls: bool) -> learning_skills_net::HubServer {
        use learning_skills_net::{HubServer, Options, TlsOptions};
        let mut o = Options::new(self.path.clone(), "Test Mac", "hub-restartable", &self.library_id);
        o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        o.advertise = false;
        o.port = self.http_port;
        if tls {
            let mut t = TlsOptions::new(self.dir.join("hub-key.der"));
            t.port = self.tls_port;
            o.tls = Some(t);
        }
        let s = HubServer::start(o).unwrap();
        self.http_port = s.port;
        if let Some(p) = s.tls_port {
            self.tls_port = p;
        }
        s
    }
}

fn rows_on(server: &learning_skills_net::HubServer) -> usize {
    server.hub().lock().unwrap().pull_rows(None, 10_000).unwrap().0.len()
}

/// A phone that holds the Mac's key, meeting the Mac back on plain HTTP
/// (its encrypted connection didn't start): it says so every round, sends
/// nothing, keeps the key, and never falls back to HTTP. Once the Mac's
/// TLS is back, it syncs, with nothing to pair again.
#[test]
fn a_pinned_phone_meeting_its_mac_back_on_http_is_told_every_round_and_sends_nothing() {
    let host = "127.0.0.1".to_string();
    let mut mac = RestartableMac::new("back-on-http");
    let server = mac.start(true);
    let (phone, old) = paired_over_http(&server, "phone-back-on-http");
    assert!(!phone.hub_pinned().unwrap());
    let token = phone.upgrade_to_tls(host.clone(), mac.http_port, old).unwrap().expect("upgraded");
    phone.sync_once(host.clone(), mac.http_port, token.clone(), true, 800).unwrap();
    assert!(phone.hub_pinned().unwrap());
    server.stop();
    // The Mac off altogether: offline, as before.
    let e = phone.sync_once(host.clone(), mac.http_port, token.clone(), true, 800).unwrap_err();
    assert!(matches!(e, EngineError::Offline), "{e:?}");

    let server = mac.start(false);
    assert_eq!(server.tls_port, None);
    let before = rows_on(&server);
    phone.create_note(None, "SYNC TEST while the Mac isn't encrypting".into()).unwrap();
    let waiting = phone.pending().unwrap().count;
    for round in 0..3 {
        let e = phone.sync_once(host.clone(), mac.http_port, token.clone(), true, 800).unwrap_err();
        assert!(matches!(e, EngineError::MacNotEncrypting), "round {round}: {e:?}");
        assert_eq!(e.to_string(), MAC_NOT_ENCRYPTING);
        assert_eq!(phone.pending().unwrap().count, waiting, "round {round}: something marked pushed");
        assert_eq!(rows_on(&server), before, "round {round}: something reached the Mac over HTTP");
        assert!(phone.hub_pinned().unwrap(), "round {round}: the Mac's key was dropped");
    }
    server.stop();

    let server = mac.start(true);
    phone.sync_once(host, mac.http_port, token, true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
    assert_eq!(rows_on(&server), before + waiting as usize);
}

/// A pinned phone whose Mac now has another key: refused every round,
/// nothing sent, and nothing re-pins it (asking for the upgrade again
/// leaves the old key). Only pairing again with a code moves it on.
#[test]
fn a_mac_with_another_key_is_refused_and_never_re_pinned_without_pairing() {
    let host = "127.0.0.1".to_string();
    let mut mac = RestartableMac::new("new-key");
    let server = mac.start(true);
    let (phone, old) = paired_over_http(&server, "phone-new-key");
    let token = phone.upgrade_to_tls(host.clone(), mac.http_port, old.clone()).unwrap().expect("upgraded");
    phone.sync_once(host.clone(), mac.http_port, token.clone(), true, 800).unwrap();
    let pinned = phone.with(|s| hub_pin(&s.conn)).unwrap();
    server.stop();

    std::fs::remove_file(mac.dir.join("hub-key.der")).unwrap();
    let server = mac.start(true);
    assert_ne!(server.pin, pinned.map(|p| p.0), "the Mac kept its key");
    let before = rows_on(&server);
    phone.create_note(None, "SYNC TEST to a Mac with another key".into()).unwrap();
    for round in 0..2 {
        let e = phone.sync_once(host.clone(), mac.http_port, token.clone(), true, 800).unwrap_err();
        assert!(matches!(e, EngineError::MacKeyChanged), "round {round}: {e:?}");
        for t in [&token, &old] {
            let _ = phone.upgrade_to_tls(host.clone(), mac.http_port, t.clone());
        }
        assert_eq!(phone.with(|s| hub_pin(&s.conn)).unwrap(), pinned, "round {round}: re-pinned without pairing");
        assert_eq!(rows_on(&server), before, "round {round}: something was sent");
    }

    let p = phone.pair(host.clone(), mac.http_port, server.new_code()).unwrap();
    assert!(!phone.hub_pinned().unwrap(), "pairing again drops the old key");
    phone.sync_once(host, mac.http_port, p.token, true, 800).unwrap();
    assert_eq!(phone.pending().unwrap().count, 0);
}

// ----- several devices upgrading to TLS while they edit ------------------

/// A device in `devices_upgrade_to_tls_while_editing_and_lose_nothing`.
struct Upgrader {
    e: Engine,
    /// The token it syncs with now; the one it was paired with.
    token: String,
    first: String,
    /// The script's step it upgrades at, and whether its app then dies
    /// before keeping the new token (it goes on with the old one, over
    /// TLS, and rotates again at its next sync).
    at: usize,
    dies: bool,
    upgraded: bool,
    rotate_again: bool,
}

fn tls_seed_count() -> u64 {
    if std::env::var("LSK_SYNC_WIDE").is_ok() { 96 } else { 12 }
}

/// Three devices paired over plain HTTP with one Mac, on loopback and
/// ports picked by the system (no Bonjour), edit, delete and sync from a
/// seeded script, each upgrading to TLS at its own step; one app dies
/// before keeping its new token; and for a few steps the Mac runs on HTTP
/// alone. A pinned device then sends nothing. At the end every device
/// agrees, every change is on the Mac once, each device really moved: it's
/// pinned, the Mac marks it TLS-only, and its first token is refused.
#[test]
fn devices_upgrade_to_tls_while_editing_and_lose_nothing() {
    let (mut refused, mut mixed, mut clashes) = (0, 0, 0);
    for seed in 1..=tls_seed_count() {
        let t = upgrade_while_editing(seed);
        refused += t.0;
        mixed += t.1;
        clashes += t.2;
    }
    // The script did what it's for.
    assert!(refused > 0, "no pinned device met the Mac on HTTP");
    assert!(mixed > 0, "no sync on HTTP while another device was already on TLS");
    assert!(clashes > 0, "no edit clashed");
}

/// One seed: (pinned syncs refused while the Mac was on HTTP, syncs over
/// HTTP while another device was on TLS, clashes kept).
fn upgrade_while_editing(seed: u64) -> (usize, usize, usize) {
    // splitmix64
    let mut rng = seed;
    let mut below = |n: u64| {
        rng = rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    };
    const STEPS: usize = 80;
    let host = "127.0.0.1".to_string();
    let mut mac = RestartableMac::new(&format!("tls-seed-{seed}"));
    let mut server = Some(mac.start(true));
    let dying = below(3) as usize;
    let mut devs: Vec<Upgrader> = (0..3)
        .map(|i| {
            let (e, token) = paired_over_http(server.as_ref().unwrap(), &format!("tls-{seed}-{i}"));
            Upgrader { e, first: token.clone(), token, at: 2 + below(STEPS as u64 - 8) as usize, dies: i == dying, upgraded: false, rotate_again: false }
        })
        .collect();
    // The Mac on HTTP alone for a few steps, once.
    let plain_from = 5 + below(STEPS as u64 - 12) as usize;
    let plain = plain_from..plain_from + 3;
    let mut refused_while_plain = 0;
    let mut mixed = 0;
    let at = |step: usize, what: &str| format!("seed {seed}, step {step}: {what}");

    for step in 0..STEPS {
        if step == plain.start {
            server.take().unwrap().stop();
            server = Some(mac.start(false));
        }
        if step == plain.end {
            server.take().unwrap().stop();
            server = Some(mac.start(true));
        }
        let on_plain = plain.contains(&step);
        for d in devs.iter_mut().filter(|d| d.at == step && !on_plain) {
            assert!(!d.e.hub_pinned().unwrap(), "{}", at(step, "pinned before its upgrade"));
            let new = d.e.upgrade_to_tls(host.clone(), mac.http_port, d.token.clone()).unwrap().expect("a TLS hub upgrades");
            assert!(d.e.hub_pinned().unwrap(), "{}", at(step, "not pinned right after its upgrade"));
            d.upgraded = true;
            if d.dies {
                d.rotate_again = true;
            } else {
                d.token = new;
            }
        }
        // A device whose upgrade fell in the plain window does it after.
        for d in devs.iter_mut().filter(|d| !d.upgraded && d.at < step && !on_plain) {
            d.at = step;
            let new = d.e.upgrade_to_tls(host.clone(), mac.http_port, d.token.clone()).unwrap().expect("a TLS hub upgrades");
            d.upgraded = true;
            if d.dies {
                d.rotate_again = true;
            } else {
                d.token = new;
            }
        }
        let dev = below(3) as usize;
        let d = &mut devs[dev];
        let notes: Vec<String> = d.e.tree().unwrap().into_iter().map(|r| r.uid).collect();
        match below(10) {
            0..2 => {
                let uid = d.e.create_note(None, format!("SYNC TEST tls {seed}.{step}")).unwrap();
                d.e.insert_block_after(uid, None, format!("c{seed}.{step}")).unwrap();
            }
            2..6 if !notes.is_empty() => {
                let uid = &notes[below(notes.len() as u64) as usize];
                if let Some(&block) = ids(&d.e, uid).first() {
                    d.e.set_block_markdown(uid.clone(), block, format!("e{seed}.{step}.{dev}"), None).unwrap();
                }
            }
            6 if !notes.is_empty() => {
                d.e.delete(notes[below(notes.len() as u64) as usize].clone()).unwrap();
            }
            _ => {
                let waiting = d.e.pending().unwrap().count;
                let before = rows_on(server.as_ref().unwrap());
                let r = d.e.sync_once(host.clone(), mac.http_port, d.token.clone(), true, 800);
                if on_plain && d.upgraded {
                    // Pinned, meeting the Mac on HTTP: told, nothing sent.
                    assert!(matches!(r, Err(EngineError::MacNotEncrypting)), "{}", at(step, &format!("{r:?}")));
                    assert_eq!(d.e.pending().unwrap().count, waiting, "{}", at(step, "marked pushed over HTTP"));
                    assert_eq!(rows_on(server.as_ref().unwrap()), before, "{}", at(step, "reached the Mac over HTTP"));
                    refused_while_plain += 1;
                } else {
                    r.unwrap_or_else(|e| panic!("{}", at(step, &format!("sync: {e:?}"))));
                    if !devs[dev].upgraded && devs.iter().any(|o| o.upgraded) {
                        mixed += 1;
                    }
                    let d = &mut devs[dev];
                    if d.rotate_again {
                        // The app's next launch: the old token worked over
                        // TLS; the upgrade asked again gives another.
                        d.token = d.e.upgrade_to_tls(host.clone(), mac.http_port, d.token.clone()).unwrap().expect("rotates again");
                        d.rotate_again = false;
                    }
                }
            }
        }
    }
    let server = server.unwrap();
    // Every upgrade happened; settle.
    for d in devs.iter_mut() {
        assert!(d.upgraded, "seed {seed}: a device never upgraded (at {})", d.at);
        if d.rotate_again {
            d.e.sync_once(host.clone(), mac.http_port, d.token.clone(), true, 800).unwrap();
            d.token = d.e.upgrade_to_tls(host.clone(), mac.http_port, d.token.clone()).unwrap().expect("rotates again");
            d.rotate_again = false;
        }
    }
    for _ in 0..4 {
        for d in &devs {
            d.e.sync_once(host.clone(), mac.http_port, d.token.clone(), true, 800).unwrap();
        }
    }
    // They agree: the same notes, titles and texts.
    let view = |e: &Engine| -> Vec<(String, String, Vec<String>)> {
        let mut v: Vec<_> = e.tree().unwrap().into_iter().map(|r| (r.uid.clone(), r.title.clone(), texts(e, &r.uid))).collect();
        v.sort();
        v
    };
    let first = view(&devs[0].e);
    for d in &devs[1..] {
        assert_eq!(view(&d.e), first, "seed {seed}: the devices don't agree");
    }
    // Every change once on the Mac, nothing waiting.
    let rows = server.hub().lock().unwrap().pull(None, 100_000).unwrap().changes;
    let ids_on_hub: std::collections::HashSet<&str> = rows.iter().map(|p| p.change.id.as_str()).collect();
    assert_eq!(ids_on_hub.len(), rows.len(), "seed {seed}: a change is on the Mac twice");
    // Each really moved to TLS.
    let mac_db = rusqlite::Connection::open(&mac.path).unwrap();
    for (i, d) in devs.iter().enumerate() {
        assert_eq!(d.e.pending().unwrap().count, 0, "seed {seed}: device {i} still has changes waiting");
        assert!(d.e.hub_pinned().unwrap(), "seed {seed}: device {i} isn't pinned");
        let id = d.e.with(|s| Ok(log::device_id(&s.conn))).unwrap();
        let tls_only: i64 = mac_db.query_row("SELECT tls_only FROM paired_devices WHERE device_id = ?", [&id], |r| r.get(0)).unwrap();
        assert_eq!(tls_only, 1, "seed {seed}: the Mac doesn't have device {i} as TLS-only");
        let old = d.e.sync_once(host.clone(), mac.http_port, d.first.clone(), true, 800);
        assert!(matches!(old, Err(EngineError::Unauthorized)), "seed {seed}: device {i}'s first token still works: {old:?}");
    }
    let clashes = first.iter().flat_map(|(_, _, t)| t).filter(|t| t.contains("also edited")).count();
    println!(
        "seed {seed}: {} changes on the Mac, {clashes} clashes kept, {refused_while_plain} pinned syncs refused while it was on HTTP, {mixed} on HTTP beside one on TLS, upgrades at {:?}",
        rows.len(),
        devs.iter().map(|d| d.at).collect::<Vec<_>>()
    );
    server.stop();
    let _ = std::fs::remove_dir_all(&mac.dir);
    (refused_while_plain, mixed, clashes)
}

/// A File block's file waits for a hub that takes them: the report says
/// so (the status line's "Files wait for the Mac to be updated"), and the
/// file stays queued. Without one waiting, nothing is said.
#[test]
fn a_file_waiting_for_a_hub_that_doesnt_take_files_is_reported() {
    use crate::blocks_tests::engine;
    use learning_skills_hub::testing::fake_hub;
    let hub = fake_hub("lib-files-wait");
    let phone = engine("phone-files-wait");
    phone.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-files-wait"))?)).unwrap();
    let t = FakeTransport::new(hub);
    assert!(!phone.sync_via(&t, true, 800).unwrap().files_wait, "nothing waits");
    let bare = phone.with(|s| Ok(learning_skills_store::files::add(&s.conn, b"%PDF-1.7\nx", "a.pdf").unwrap())).unwrap();
    let r = phone.sync_via(&t, true, 800).unwrap();
    assert!(r.files_wait, "{r:?}");
    let pushed = phone.with(|s| Ok(learning_skills_store::assets::get(&s.conn, &format!("files/{bare}"))?.map(|a| a.pushed))).unwrap();
    assert_eq!(pushed, Some(false));
}

/// A Mac with its own library and hub, on this machine only.
fn a_mac(name: &str) -> (Engine, learning_skills_net::HubServer, std::path::PathBuf) {
    use learning_skills_net::{HubServer, Options};
    let library = format!("lib-{name}-{}", std::process::id());
    let dir = std::env::temp_dir().join(format!("lsa-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");
    let mac = Engine::open(db.to_string_lossy().into_owned(), "Mac".into()).unwrap();
    mac.with(|s| Ok(log::enable_sync(&s.conn, Some(&library))?)).unwrap();
    let mut o = Options::new(db, "Test Mac", &format!("hub-{name}-{}", std::process::id()), &library);
    o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    o.advertise = false;
    (mac, HubServer::start(o).unwrap(), dir)
}

/// Paired with another Mac (hub-went-back.md, step C), the phone marks a
/// start over at once, before any sync; the new Mac then gets its notes,
/// an edit still waiting among them. Paired again with the same Mac,
/// nothing is marked.
#[test]
fn pairing_another_mac_starts_over_and_brings_it_the_phones_notes() {
    let (first, first_hub, first_dir) = a_mac("pair-first");
    let phone = crate::blocks_tests::engine("phone-pair-two-macs");
    let uid = phone.create_note(None, "SYNC TEST moved".into()).unwrap();
    phone.set_markdown(uid.clone(), "First words.".into()).unwrap();
    let p = phone.pair("127.0.0.1".into(), first_hub.port, first_hub.new_code()).unwrap();
    phone.sync_once("127.0.0.1".into(), first_hub.port, p.token, true, 800).unwrap();
    let restating = |e: &Engine| e.with(|s| Ok(learning_skills_store::read_meta_in(&s.conn, log::META_RESTATING))).unwrap();
    phone.pair("127.0.0.1".into(), first_hub.port, first_hub.new_code()).unwrap();
    assert_eq!(restating(&phone), None, "the same Mac again");
    phone.set_markdown(uid, "Edited, not sent yet.".into()).unwrap();

    let (second, second_hub, second_dir) = a_mac("pair-second");
    let p = phone.pair("127.0.0.1".into(), second_hub.port, second_hub.new_code()).unwrap();
    assert_eq!(restating(&phone).as_deref(), Some("1"), "another Mac: start over at once");
    phone.sync_once("127.0.0.1".into(), second_hub.port, p.token, true, 800).unwrap();
    second.sync_via(&learning_skills_hub::LocalTransport { hub: second_hub.hub() }, true, 800).unwrap();
    let on_second: Vec<String> = second.tree().unwrap().into_iter().map(|r| second.markdown(r.uid).unwrap()).collect();
    assert!(on_second.iter().any(|t| t.contains("Edited, not sent yet.")), "{on_second:?}");
    drop((first, first_hub, second, second_hub));
    let _ = std::fs::remove_dir_all(&first_dir);
    let _ = std::fs::remove_dir_all(&second_dir);
}

// A File block's file, as the phone shows it (file-sync.md, step 6).

/// A hub for File blocks' files: whether its hello says it takes them,
/// and the bytes it answers with for any file (`None`: it hasn't it).
struct FilesHub {
    inner: FakeTransport,
    takes: std::cell::Cell<bool>,
    serves: std::cell::RefCell<Option<Vec<u8>>>,
}

impl Transport for FilesHub {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn takes_files(&self) -> Result<bool, TransportError> {
        Ok(self.takes.get())
    }
    fn get_into(&self, _name: &str, out: &mut dyn std::io::Write, _max: u64) -> Result<Option<String>, TransportError> {
        let Some(bytes) = self.serves.borrow().clone() else { return Ok(None) };
        out.write_all(&bytes).map_err(|e| TransportError::Permanent(e.to_string()))?;
        Ok(Some(learning_skills_store::assets::sha256_hex(&bytes)))
    }
}

/// A File block for `bare`, shown as `shown`, at the end of note `uid`:
/// its id.
fn file_block(phone: &Engine, uid: &str, bare: &str, shown: &str) -> u64 {
    phone
        .with(|s| {
            let id = s.id(uid)?;
            let block_id = learning_skills_core::block::random_block_id();
            let b = learning_skills_core::Block::new(learning_skills_core::BlockId(block_id), learning_skills_core::BlockKind::File { path: bare.into(), name: shown.into() });
            s.lib.get_mut(id).unwrap().blocks.push(b);
            s.lib.mark_dirty(id);
            s.save()?;
            Ok(block_id)
        })
        .unwrap()
}

const LECTURE: &[u8] = b"%PDF-1.7\nthe lecture's pages";

/// The bare name `bytes` would have as `original`.
fn bare_name(bytes: &[u8], original: &str) -> String {
    format!("{}-{original}", &learning_skills_store::assets::sha256_hex(bytes)[..8])
}

#[test]
fn a_file_made_here_is_on_this_device_with_its_kind_size_and_path() {
    use crate::{FileKind, FileStateKind};
    let phone = crate::blocks_tests::engine("phone-file-here");
    let uid = phone.create_note(None, "SYNC TEST files".into()).unwrap();
    let pdf = phone.with(|s| Ok(learning_skills_store::files::add(&s.conn, LECTURE, "lecture.pdf").unwrap())).unwrap();
    let text = phone.with(|s| Ok(learning_skills_store::files::add(&s.conn, b"-- plain words\nprint('hi')", "script.lua").unwrap())).unwrap();
    let a = file_block(&phone, &uid, &pdf, "Lecture.pdf");
    let b = file_block(&phone, &uid, &text, "script.lua");
    let again = file_block(&phone, &uid, &pdf, "Lecture again.pdf");
    let states = phone.file_states(uid.clone()).unwrap();
    assert_eq!(states.iter().map(|f| f.block_id).collect::<Vec<_>>(), [a, b, again], "one per File block, in order");
    let first = &states[0];
    assert_eq!((first.name.as_str(), first.kind, first.state, first.size_bytes), ("Lecture.pdf", FileKind::Pdf, FileStateKind::OnThisDevice, Some(LECTURE.len() as u64)));
    let path = std::path::PathBuf::from(first.path.as_deref().expect("a path when it's here"));
    assert_eq!(path.file_name().unwrap().to_str(), Some(pdf.as_str()));
    assert_eq!(path.parent().unwrap().file_name().unwrap(), "files");
    assert_eq!(std::fs::read(&path).unwrap(), LECTURE);
    // A Lua file is text, from what's in it: the phone shows it, never runs it.
    assert_eq!((states[1].kind, states[1].state), (FileKind::Text, FileStateKind::OnThisDevice));
    assert_eq!(states[2].name, "Lecture again.pdf");
    // Changed on disk to a script under its PDF name: the kind is what's
    // in it now, so the phone shows it as text and never hands it on.
    std::fs::write(&path, b"#!/bin/sh\necho not a pdf").unwrap();
    assert_eq!(phone.file_states(uid.clone()).unwrap()[0].kind, FileKind::Text);
    assert!(matches!(phone.file_states("no-such-note".into()), Err(EngineError::NotFound)));
}

#[test]
fn a_file_not_here_says_where_it_is_and_why_it_hasnt_come() {
    use crate::{FileKind, FileStateKind};
    let phone = crate::blocks_tests::engine("phone-file-away");
    phone.with(|s| Ok(log::enable_sync(&s.conn, Some("lib-file-away"))?)).unwrap();
    let uid = phone.create_note(None, "SYNC TEST a file on the Mac".into()).unwrap();
    let bare = bare_name(LECTURE, "lecture.pdf");
    let block = file_block(&phone, &uid, &bare, "Lecture.pdf");
    let state = |e: &Engine| {
        let s = e.file_states(uid.clone()).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].block_id, block);
        assert_eq!(s[0].path, None, "no path unless it's here");
        (s[0].state, s[0].kind)
    };
    assert_eq!(state(&phone), (FileStateKind::OnYourMac, FileKind::Pdf), "by its name until it's here");

    let hub = FilesHub { inner: FakeTransport::new(learning_skills_hub::testing::fake_hub("lib-file-away")), takes: true.into(), serves: None.into() };
    phone.sync_via(&hub, false, 800).unwrap();
    assert_eq!(state(&phone).0, FileStateKind::WaitingForWifi);
    hub.takes.set(false);
    phone.sync_via(&hub, true, 800).unwrap();
    assert_eq!(state(&phone).0, FileStateKind::MacNeedsUpdate);
    hub.takes.set(true);
    phone.sync_via(&hub, true, 800).unwrap();
    assert_eq!(state(&phone).0, FileStateKind::OnYourMac, "on Wi-Fi, and the Mac hasn't sent it yet");
    // Bytes that aren't the file its name says: refused, never named.
    *hub.serves.borrow_mut() = Some(b"%PDF-1.7\nother pages".to_vec());
    phone.sync_via(&hub, true, 800).unwrap();
    assert_eq!(state(&phone).0, FileStateKind::Damaged);
    *hub.serves.borrow_mut() = Some(LECTURE.to_vec());
    phone.sync_via(&hub, true, 800).unwrap();
    let s = phone.file_states(uid.clone()).unwrap();
    assert_eq!((s[0].state, s[0].kind, s[0].size_bytes), (FileStateKind::OnThisDevice, FileKind::Pdf, Some(LECTURE.len() as u64)));
    assert!(s[0].path.is_some());
}
