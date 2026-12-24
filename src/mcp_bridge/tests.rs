//! The bridge without the app's window: a thread stands in for the main
//! thread, applying calls to a library in memory and saving it the way
//! the app does (`save_changes_in`).

use super::*;
use crate::mcp::{Asked, Ctx, Outcome, apply_checked, direct_in};
use learning_skills_core::{DocId, Library, format::markdown};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A fresh folder with a short path (a socket's path is at most 104
/// bytes).
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsb-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The "app": its library in memory (two notes, saved), and a thread
/// that applies each call to it, then saves what changed.
struct App {
    lib: Arc<Mutex<Library>>,
    calls: Arc<Mutex<usize>>,
    _bridge: Bridge,
    dir: PathBuf,
}

fn app(name: &str) -> (App, DocId, DocId) {
    let d = dir(name);
    let db = d.join("library.db");
    let conn = crate::persistence::open_at(&db).unwrap();
    let mut lib = Library::new();
    let a = lib.create_note("A", None).unwrap();
    let b = lib.create_note("B", None).unwrap();
    lib.get_mut(a).unwrap().blocks = markdown::from_markdown("a's text");
    lib.get_mut(b).unwrap().blocks = markdown::from_markdown("b's text");
    crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
    let lib = Arc::new(Mutex::new(lib));
    let calls = Arc::new(Mutex::new(0));
    let (tx, rx) = async_channel::unbounded::<Call>();
    let bridge = Bridge::start(&d, tx).unwrap();
    let (l, c, assets) = (lib.clone(), calls.clone(), d.join("assets"));
    std::thread::spawn(move || {
        let conn = crate::persistence::open_at(&db).unwrap();
        while let Ok(call) = rx.recv_blocking() {
            *c.lock().unwrap() += 1;
            let mut lib = l.lock().unwrap();
            // Checked as the app checks; a question nobody answers is kept.
            let access = crate::ai_lock::access_in(&conn).unwrap();
            let out = apply_checked(&mut lib, &Ctx { assets: &assets, web_ok: false }, &access, &call.tool, &call.args, Asked::No).map(|o| match o {
                Outcome::Done(parts) => Ok(parts),
                Outcome::Ask(_) => Ok(vec![json!({ "type": "text", "text": crate::ai_ask::KEPT })]),
            });
            let out = out.and_then(|r| r);
            crate::persistence::save_changes_in(&conn, &mut lib, 2).unwrap();
            let _ = call.reply.send(out);
        }
    });
    (App { lib, calls, _bridge: bridge, dir: d }, a, b)
}

fn answered(f: Forward) -> Result<Vec<Value>, String> {
    match f {
        Forward::Answered(r) => r,
        Forward::NoApp => panic!("no app answered"),
    }
}

fn text(parts: &[Value]) -> &str {
    parts[0]["text"].as_str().unwrap()
}

/// (a) A note the AI makes is made in the app's own library, by
/// `create_note` (a UUID slug). What the app had in memory and not yet
/// saved (an edit of B) is kept: the app's one save writes both.
#[test]
fn a_forwarded_create_note_is_made_in_the_apps_library_and_its_edits_survive() {
    let (app, _a, b) = app("create");
    app.lib.lock().unwrap().get_mut(b).unwrap().blocks = markdown::from_markdown("b, typed in the app");

    let out = answered(forward(&app.dir, "create_note", &json!({ "title": "SYNC TEST new" }))).unwrap();
    let v: Value = serde_json::from_str(text(&out)).unwrap();
    let id = DocId(v["id"].as_u64().unwrap());
    let slug = v["slug"].as_str().unwrap().to_string();
    assert!(uuid::Uuid::parse_str(&slug).is_ok(), "{slug}");

    let lib = app.lib.lock().unwrap();
    assert_eq!(lib.slug(id), Some(slug.as_str()), "the app's library has the new note");
    assert_eq!(lib.get(id).unwrap().title.text, "SYNC TEST new");
    drop(lib);
    // On disk: the new note and B's edit, both.
    let conn = crate::persistence::open_at(&app.dir.join("library.db")).unwrap();
    let disk = crate::persistence::read_library(&conn).unwrap();
    assert_eq!(disk.slug(id), Some(slug.as_str()));
    assert!(markdown::to_markdown(disk.get(b).unwrap()).contains("b, typed in the app"));
    let _ = std::fs::remove_dir_all(&app.dir);
}

/// Sends `lines` as they are and reads the one reply line.
fn raw(dir: &Path, lines: &[&str]) -> Value {
    let mut s = UnixStream::connect(socket_path(dir)).unwrap();
    // The app answers and closes as soon as a line fails its check: a
    // later line may not be taken (a broken pipe), the answer is there.
    for l in lines {
        if writeln!(s, "{l}").is_err() {
            break;
        }
    }
    let mut r = BufReader::new(s);
    serde_json::from_slice(&read_line(&mut r, MAX_REPLY).unwrap()).unwrap()
}

fn token(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(TOKEN)).unwrap()
}

/// (b) Without the token, or with a wrong one, nothing reaches the app.
#[test]
fn a_wrong_or_missing_token_is_refused() {
    let (app, _, _) = app("token");
    let call = json!({ "tool": "create_note", "args": { "title": "x" } }).to_string();
    let mut wrong = token(&app.dir);
    wrong.replace_range(0..1, if wrong.starts_with('0') { "1" } else { "0" });
    for first in [json!({ "token": wrong }).to_string(), json!({}).to_string(), json!({ "token": "" }).to_string(), call.clone()] {
        let v = raw(&app.dir, &[&first, &call]);
        assert_eq!(v["err"], "not allowed", "{first}");
    }
    assert_eq!(*app.calls.lock().unwrap(), 0, "nothing was applied");
    assert_eq!(app.lib.lock().unwrap().len(), 2);
    // The token and the socket are for this user only.
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&app.dir.join(TOKEN)), mode(&socket_path(&app.dir))), (0o600, 0o600));
    // Nothing is left from binding it.
    let left: Vec<_> = std::fs::read_dir(&app.dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".lskills-")).collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&app.dir);
}

/// (c) A socket left by an app that crashed: no app, found at once, so
/// the call goes the direct way. A new app replaces the file; one
/// that's answering is left alone.
/// A socket file nobody listens on, as a crashed app leaves it: bound and
/// never listened on. A listener bound and closed here instead was copied
/// into any child another test forked in between, and until that child's
/// exec it still took connections (seen under load).
fn stale_socket(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: a socket made, bound to a zeroed address filled within its
    // bounds, and closed; nothing else uses the fd.
    let err = unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        let mut a: libc::sockaddr_un = std::mem::zeroed();
        a.sun_family = libc::AF_UNIX as libc::sa_family_t;
        assert!(bytes.len() < a.sun_path.len());
        for (d, s) in a.sun_path.iter_mut().zip(bytes) {
            *d = *s as libc::c_char;
        }
        let r = libc::bind(fd, &a as *const libc::sockaddr_un as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t);
        let err = (r != 0).then(std::io::Error::last_os_error);
        libc::close(fd);
        err
    };
    assert!(err.is_none(), "{err:?}");
}

#[test]
fn a_stale_socket_means_no_app_and_is_replaced() {
    let d = dir("stale");
    stale_socket(&socket_path(&d)); // the file stays, nobody listens
    std::fs::write(d.join(TOKEN), "old").unwrap();
    // Refused, not timed out: any wait would be `IDLE` (10 s) at least, so
    // half of it is only a failsafe, however loaded the machine.
    let (tx, rx) = std::sync::mpsc::channel();
    let at = d.clone();
    std::thread::spawn(move || {
        let _ = tx.send(matches!(forward(&at, "list_notes", &json!({})), Forward::NoApp));
    });
    assert_eq!(rx.recv_timeout(IDLE / 2), Ok(true), "no app, found without waiting for a timeout");

    let (tx, _rx) = async_channel::unbounded();
    let bridge = Bridge::start(&d, tx).unwrap();
    assert_ne!(token(&d), "old");
    let (tx2, _rx2) = async_channel::unbounded();
    assert!(Bridge::start(&d, tx2).is_err(), "a live app's socket is not taken over");
    drop(bridge);
    assert!(!socket_path(&d).exists() && !d.join(TOKEN).exists(), "removed when the app quits");
    assert!(matches!(forward(&d, "list_notes", &json!({})), Forward::NoApp));
    let _ = std::fs::remove_dir_all(&d);
}

/// The exclusive lock, tried for up to a second. A child another test
/// forks keeps a copy of our lock file until its exec, so a lock just
/// released can look busy for a moment (it never lets two in). Only for
/// "it's free now"; "it's held" is checked with one try.
fn exclusive_lock_soon(db: &std::path::Path) -> Option<std::fs::File> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(f) = exclusive_lock(db) {
            return Some(f);
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// (d) The direct path holds the lock alone: the app, starting, can't
/// take its shared lock until the call is done, and waits for it. While
/// the app holds its lock, the direct path can't run.
#[test]
fn the_direct_path_and_the_app_never_write_at_once() {
    let d = dir("lock");
    let db = d.join("library.db");
    let direct = exclusive_lock(&db).unwrap();
    assert!(crate::persistence::hold_app_lock(&db).is_none(), "the app can't open during a direct call");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(direct);
    });
    let t = Instant::now();
    let app_lock = hold_app_lock_waiting(&db, Duration::from_secs(2)).expect("the app gets its lock after the call");
    assert!(t.elapsed() >= Duration::from_millis(150));
    release.join().unwrap();
    assert!(exclusive_lock(&db).is_none(), "no direct call while the app runs");
    drop(app_lock);
    assert!(exclusive_lock_soon(&db).is_some());
    // Held past the wait: the app gives up waiting (and says so).
    let _held = exclusive_lock_soon(&db).unwrap();
    assert!(hold_app_lock_waiting(&db, Duration::from_millis(100)).is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// (e) Every tool answers through the app exactly as it does directly,
/// on the same library; but a delete, which asks first, is asked about
/// through the app (here: kept, nobody answers) and refused directly
/// (no one to ask).
#[test]
fn replies_through_the_app_are_the_direct_replies() {
    let (app, a, b) = app("same");
    // The same library on disk, for the direct path.
    let twin = dir("same-direct");
    let src = crate::persistence::open_at(&app.dir.join("library.db")).unwrap();
    src.execute("VACUUM INTO ?1", [twin.join("library.db").to_str().unwrap()]).unwrap();
    let conn = crate::persistence::open_at(&twin.join("library.db")).unwrap();
    let assets = twin.join("assets");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect x="2" y="2" width="30" height="10"/></svg>"#;
    let (a, b) = (a.0.to_string(), b.0.to_string());
    let calls = [
        ("list_notes", json!({})),
        ("read_note", json!({ "id_or_slug": a })),
        ("search", json!({ "query": "text" })),
        ("write_note", json!({ "id_or_slug": a, "markdown": "a, rewritten" })),
        ("read_note", json!({ "id_or_slug": a })),
        ("view_image", json!({ "id_or_slug": b })),
        ("add_svg", json!({ "note": "nope", "svg": svg })),
        ("delete_note", json!({ "id_or_slug": b })),
        ("list_notes", json!({})),
        ("read_note", json!({ "id_or_slug": "nope" })),
        ("no_such_tool", json!({})),
    ];
    for (tool, args) in calls {
        let via_app = answered(forward(&app.dir, tool, &args));
        let direct = direct_in(&conn, &Ctx { assets: &assets, web_ok: false }, tool, &args, 2);
        if tool == "delete_note" {
            assert_eq!(via_app, Ok(vec![json!({ "type": "text", "text": crate::ai_ask::KEPT })]), "kept: an answer, not an error");
            assert_eq!(direct, Err(crate::mcp::OPEN_THE_APP.to_string()));
            continue;
        }
        assert_eq!(via_app, direct, "{tool} {args}");
    }
    let _ = std::fs::remove_dir_all(&app.dir);
    let _ = std::fs::remove_dir_all(&twin);
}

/// (f) The bridge checks what it's sent: a call too long, a tool we
/// don't have, arguments that aren't an object. Nothing is applied.
#[test]
fn calls_that_dont_pass_the_checks_are_refused() {
    let (app, _, _) = app("checks");
    let t = json!({ "token": token(&app.dir) }).to_string();
    let cases = [
        (json!({ "tool": "rm_rf", "args": {} }).to_string(), "unknown tool: rm_rf"),
        (json!({ "tool": "list_notes", "args": [1] }).to_string(), "the tool's arguments must be an object"),
        (json!({ "tool": "list_notes", "args": "x" }).to_string(), "the tool's arguments must be an object"),
        (json!({ "args": {} }).to_string(), "the call names no tool"),
        ("not json".to_string(), "the call isn't JSON"),
        (format!("{{\"tool\":\"write_note\",\"args\":{{\"markdown\":\"{}\"}}}}", "x".repeat(MAX_CALL as usize + 10)), "the call is too long or cut off; nothing was changed"),
    ];
    for (call, err) in cases {
        let v = raw(&app.dir, &[&t, &call]);
        assert_eq!(v["err"], err, "{}", &call[..call.len().min(60)]);
    }
    assert_eq!(*app.calls.lock().unwrap(), 0);
    // `args` left out is `{}`.
    let v = raw(&app.dir, &[&t, &json!({ "tool": "list_notes" }).to_string()]);
    assert!(v["ok"].is_array(), "{v}");
    let _ = std::fs::remove_dir_all(&app.dir);
}

#[test]
fn the_token_compare_is_exact() {
    assert!(same(b"abc", b"abc"));
    assert!(!same(b"abc", b"abd") && !same(b"abc", b"ab") && !same(b"", b"a"));
    assert_eq!(new_token().len(), 64);
    assert_ne!(new_token(), new_token());
}

/// A folder too deep for a socket's 104 bytes: the socket goes in this
/// user's temporary folder, and calls still reach the app.
#[test]
fn a_deep_folder_still_gets_a_socket() {
    let top = dir("deep");
    let d = top.join("a".repeat(60)).join("Library/Application Support/learning-skills-app");
    assert!(d.join(SOCKET).as_os_str().len() > 104);
    let p = socket_path(&d);
    assert!(p.as_os_str().len() < 104 && p.starts_with(std::env::temp_dir()), "{}", p.display());
    assert_eq!(p, socket_path(&d), "both sides find the same one");
    let (tx, rx) = async_channel::unbounded::<Call>();
    let bridge = Bridge::start(&d, tx).unwrap();
    std::thread::spawn(move || {
        while let Ok(c) = rx.recv_blocking() {
            let _ = c.reply.send(Ok(vec![json!({ "type": "text", "text": c.tool })]));
        }
    });
    assert_eq!(text(&answered(forward(&d, "list_notes", &json!({}))).unwrap()), "list_notes");
    drop(bridge);
    assert!(!p.exists());
    let _ = std::fs::remove_dir_all(&top);
}

/// A socket that can't be made leaves no token behind.
#[test]
fn a_bridge_that_cant_start_leaves_nothing() {
    let d = dir("nostart");
    std::fs::create_dir_all(socket_path(&d)).unwrap(); // a folder in the socket's place
    std::fs::write(socket_path(&d).join("x"), "").unwrap();
    let (tx, _rx) = async_channel::unbounded();
    assert!(Bridge::start(&d, tx).is_err());
    assert!(!d.join(TOKEN).exists());
    let _ = std::fs::remove_dir_all(&d);
}

// ---- Ollama's calls inside the app (`in_app`) ----

/// The app's loop for its in-app channel, as `start_mcp_bridge` runs it
/// (`asked_now`, then `deliver`), on a temporary library; and the
/// sender `in_app` uses.
fn ollama_app(name: &str) -> (async_channel::Sender<Call>, Arc<Mutex<Library>>, PathBuf, DocId, DocId) {
    let d = dir(name);
    let db = d.join("library.db");
    let conn = crate::persistence::open_at(&db).unwrap();
    let mut lib = Library::new();
    let a = lib.create_note("A", None).unwrap();
    let b = lib.create_note("B", None).unwrap();
    crate::persistence::save_changes_in(&conn, &mut lib, 1).unwrap();
    let lib = Arc::new(Mutex::new(lib));
    let (tx, rx) = async_channel::unbounded::<Call>();
    let (l, assets) = (lib.clone(), d.join("assets"));
    std::thread::spawn(move || {
        while let Ok(call) = rx.recv_blocking() {
            let access = crate::ai_lock::access_in(&conn).unwrap();
            let res = apply_checked(&mut l.lock().unwrap(), &Ctx { assets: &assets, web_ok: false }, &access, &call.tool, &call.args, asked_now());
            deliver(call, res);
        }
    });
    (tx, lib, d, a, b)
}

/// The open question's id, once there is one.
fn asked_id() -> u64 {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some((id, _, _)) = crate::ai_ask::question() {
            return id;
        }
        assert!(Instant::now() < until, "nothing was asked");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_ollama_delete_asks_first_and_is_done_only_on_yes() {
    let _t = crate::ai_ask::tests::turn();
    let (tx, lib, d, a, b) = ollama_app("ollama-del");
    for (answer, gone) in [(crate::ai_ask::Answer::Keep, false), (crate::ai_ask::Answer::Yes, true)] {
        let t = tx.clone();
        let call = std::thread::spawn(move || ask(&t, "delete_note".into(), json!({ "id_or_slug": b.0.to_string() })));
        let id = asked_id();
        assert!(lib.lock().unwrap().get(b).is_some(), "nothing deleted while it asks");
        // While it asks, Ollama's next change waits, and a read goes ahead.
        let edit = ask(&tx, "write_note".into(), json!({ "id_or_slug": a.0.to_string(), "markdown": "x" }));
        assert_eq!(edit, Err(crate::mcp::WAITING.to_string()));
        assert!(ask(&tx, "list_notes".into(), json!({})).is_ok());
        crate::ai_ask::settle(id, answer, |tool, args| {
            let access = learning_skills_core::ai_access::AiAccess::default();
            match apply_checked(&mut lib.lock().unwrap(), &Ctx { assets: &d, web_ok: false }, &access, tool, args, Asked::Yes)? {
                Outcome::Done(p) => Ok(p),
                Outcome::Ask(_) => Err("asked again".into()),
            }
        });
        let reply = call.join().unwrap();
        let reply = reply.unwrap_or_else(|e| panic!("{answer:?} isn't an error: {e}"));
        assert_eq!(reply[0]["text"] == crate::ai_ask::KEPT, !gone, "{answer:?}: {reply:?}");
        assert_eq!(lib.lock().unwrap().get(b).is_none(), gone, "{answer:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_ollama_write_to_a_hands_off_note_is_refused() {
    let _t = crate::ai_ask::tests::turn();
    let (tx, lib, d, a, _) = ollama_app("ollama-hands");
    let conn = crate::persistence::open_at(&d.join("library.db")).unwrap();
    crate::ai_lock::set_in(&conn, crate::ai_lock::List::HandsOff, &[a], true).unwrap();
    let r = ask(&tx, "write_note".into(), json!({ "id_or_slug": a.0.to_string(), "markdown": "changed" }));
    assert!(r.as_ref().is_err_and(|e| e.contains("hands-off")), "{r:?}");
    assert!(!crate::ai_ask::asking(), "refused, not asked");
    assert!(!markdown::to_markdown(lib.lock().unwrap().get(a).unwrap()).contains("changed"));
    // Reading it is fine.
    assert!(ask(&tx, "read_note".into(), json!({ "id_or_slug": a.0.to_string() })).is_ok());
    let _ = std::fs::remove_dir_all(&d);
}

/// The turn a call is part of crosses the socket with it, and a call
/// without one arrives without one.
#[test]
fn a_calls_turn_crosses_the_socket() {
    let d = dir("turn");
    let (tx, rx) = async_channel::unbounded::<Call>();
    let _bridge = Bridge::start(&d, tx).unwrap();
    let seen = std::thread::spawn(move || {
        let mut turns = Vec::new();
        while let Ok(call) = rx.recv_blocking() {
            turns.push(call.turn);
            let _ = call.reply.send(Ok(vec![]));
            if turns.len() == 2 {
                break;
            }
        }
        turns
    });
    assert!(answered(forward_for(&d, "list_notes", &json!({}), Some(9))).is_ok());
    assert!(answered(forward_for(&d, "list_notes", &json!({}), None)).is_ok());
    assert_eq!(seen.join().unwrap(), vec![Some(9), None]);
    let _ = std::fs::remove_dir_all(&d);
}

/// A call that names a turn must name this run of the app: one from an
/// earlier run's `claude` (it can read the new app's token, and its turn's
/// number may be in use again), or from an older tool server that names
/// no run, is refused and changes nothing. A call outside any turn is
/// applied as before, whatever it says of a run.
#[test]
fn a_turns_call_from_another_run_of_the_app_is_refused() {
    let (app, _a, _b) = app("run");
    let _folder = Folder(app.dir.clone());
    let notes = app.lib.lock().unwrap().len();
    let make = json!({ "title": "SYNC TEST from an earlier run" });
    for run in [Some("0123456789abcdef0123456789abcdef"), Some(""), None] {
        assert_eq!(answered(forward_as(&app.dir, "create_note", &make, Some(9), run)), Err(EARLIER_RUN.into()), "{run:?}");
    }
    // An older tool server's line, as it was written.
    let old = raw(&app.dir, &[&json!({ "token": token(&app.dir) }).to_string(), &json!({ "tool": "create_note", "args": make, "turn": 9 }).to_string()]);
    assert_eq!(old["err"], EARLIER_RUN, "{old}");
    assert_eq!((app.lib.lock().unwrap().len(), *app.calls.lock().unwrap()), (notes, 0), "nothing reached the app's library");
    // This run's turn, and a call outside any turn.
    assert!(answered(forward_as(&app.dir, "create_note", &make, Some(9), Some(run_id()))).is_ok());
    assert!(answered(forward_as(&app.dir, "create_note", &make, None, None)).is_ok());
    assert!(answered(forward_as(&app.dir, "create_note", &make, None, Some("another"))).is_ok());
    assert_eq!(app.lib.lock().unwrap().len(), notes + 3);
}

/// A test's folder, removed when the test lets go of it, also when it
/// failed.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The app has gone (no socket answers): the tool server one of its turns
/// started refuses what its `claude` still sends, and nothing is written
/// to the library on disk; one started outside the app (Neovim's, a
/// terminal's) applies the call itself, as before.
#[test]
fn a_turns_tool_server_refuses_once_the_app_has_gone() {
    let d = dir("gone");
    let _folder = Folder(d.clone());
    let make = json!({ "title": "SYNC TEST after the app" });
    let gone = || forward_as(&d, "create_note", &make, Some(9), Some(run_id()));
    assert!(matches!(gone(), Forward::NoApp));
    let direct = std::cell::Cell::new(0);
    let applied = || {
        direct.set(direct.get() + 1);
        Ok(vec![json!({ "type": "text", "text": "applied on disk" })])
    };
    assert_eq!(route_from(gone(), true, applied), Err(APP_GONE.into()));
    assert_eq!(direct.get(), 0, "the direct path isn't taken for a turn's call");
    assert_eq!(text(&route_from(gone(), false, applied).unwrap()), "applied on disk");
    assert_eq!(direct.get(), 1);
    // With the app there, its answer is the answer either way.
    for of_a_turn in [true, false] {
        let said = Forward::Answered(Ok(vec![json!({ "type": "text", "text": "the app's" })]));
        assert_eq!(text(&route_from(said, of_a_turn, applied).unwrap()), "the app's");
    }
    assert_eq!(direct.get(), 1);
}

/// A call that takes a while off the main thread (a file being read)
/// isn't answered with what it read once the AI was stopped meanwhile.
#[test]
fn a_file_read_when_the_ai_is_stopped_isnt_handed_over() {
    let _turn = crate::ai_ask::tests::turn();
    let read = || Ok(vec![json!({ "type": "text", "text": "the file's words" })]);
    // Its turn stopped while it was read. (`u64::MAX`: no stop of another
    // test's counts for it.)
    let turn = crate::ai_journal::new_turn();
    assert_eq!(text(&unless_stopped(u64::MAX, Some(turn), read()).unwrap()), "the file's words");
    stop_turn(turn);
    assert_eq!(unless_stopped(u64::MAX, Some(turn), read()), Err(STOPPED.into()));
    // A call outside a turn, sent before a Stop.
    let sent = stops();
    stop_calls();
    assert_eq!(unless_stopped(sent, None, read()), Err(STOPPED.into()));
    assert_eq!(text(&unless_stopped(u64::MAX, None, read()).unwrap()), "the file's words");
}
