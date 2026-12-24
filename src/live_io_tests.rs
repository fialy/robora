//! Live never waits on its `claude` process on the main thread: a turn
//! written while it's busy and not reading its stdin, and closing the
//! session, both come back at once (agent-speed.md, phase 2, part 4).

use std::time::{Duration, Instant};

/// A `claude` that's busy for `secs` (reads nothing), then reads two
/// turns and writes how many bytes they were to `out`.
fn busy_claude(dir: &std::path::Path, secs: u32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    let fake = dir.join("claude");
    let out = dir.join("out");
    std::fs::write(&fake, format!("#!/bin/sh\nsleep {secs}\nhead -n 2 | wc -c > \"{0}.tmp\" && mv \"{0}.tmp\" \"{0}\"\n", out.display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

#[test]
fn a_long_turn_to_a_busy_claude_comes_back_at_once() {
    // Live runs in the app's folder: a test's own.
    let _app = crate::persistence::TestDir::new("live-busy");
    let dir = std::env::temp_dir().join(format!("lsk-live-busy-{}", std::process::id()));
    let fake = busy_claude(&dir, 2);
    let (tx, _rx) = async_channel::unbounded();
    let s = super::LiveSession::spawn(&fake, &dir.join("mcp.json"), crate::web_pages::Web::Off, tx).unwrap();
    // More than a pipe holds (64 KB): the note's body in the first turn.
    let long = "a paragraph of the open note. ".repeat(10_000);
    let t = Instant::now();
    s.send_user(&long);
    s.send_user("and a second turn");
    assert!(t.elapsed() < Duration::from_millis(50), "the turns were handed over at once: {:?}", t.elapsed());
    // Still delivered, in full, once it reads.
    let until = Instant::now() + Duration::from_secs(10);
    while !dir.join("out").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    let n: usize = std::fs::read_to_string(dir.join("out")).unwrap().trim().parse().unwrap();
    assert!(n > long.len(), "it got both turns: {n} bytes");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_a_session_with_a_busy_claude_comes_back_at_once() {
    // Live runs in the app's folder: a test's own.
    let _app = crate::persistence::TestDir::new("live-close");
    let dir = std::env::temp_dir().join(format!("lsk-live-close-{}", std::process::id()));
    let fake = busy_claude(&dir, 2);
    let (tx, _rx) = async_channel::unbounded();
    let s = super::LiveSession::spawn(&fake, &dir.join("mcp.json"), crate::web_pages::Web::Off, tx).unwrap();
    s.send_user(&"x".repeat(200_000));
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_millis(50), "closed at once: {:?}", t.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A call comes with its arguments: they name its step.
#[test]
fn a_tool_call_keeps_its_arguments() {
    let v = serde_json::json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "name": "mcp__learning-skills-app__search", "input": { "query": "naga" } },
    ] } });
    let got = super::parse_events(&v);
    assert!(
        matches!(&got[..], [super::LiveEvent::ToolCall(name, args)] if name.ends_with("__search") && args["query"] == "naga"),
        "{} events",
        got.len()
    );
}

/// A Live session's `claude` gets the session's number and this run of
/// the app's word, which its tool server sends back with each call. Once
/// the session has ended, calls with that number are refused
/// (`mcp_bridge::route_call`), and a question of its still open is closed.
#[test]
fn a_sessions_calls_are_refused_once_it_has_ended() {
    use std::os::unix::fs::PermissionsExt;
    struct Folder(std::path::PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _app = crate::persistence::TestDir::new("live-turn");
    let _turn = crate::ai_ask::tests::turn();
    let dir = std::env::temp_dir().join(format!("lsk-live-turn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _folder = Folder(dir.clone());
    let fake = dir.join("claude");
    let script = format!(
        "#!/bin/sh\nprintf '%s %s' \"${}\" \"${}\" > \"{2}.tmp\" && mv \"{2}.tmp\" \"{2}\"\nsleep 5\n",
        crate::mcp_bridge::TURN_ENV,
        crate::mcp_bridge::RUN_ENV,
        dir.join("said").display()
    );
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (tx, _rx) = async_channel::unbounded();
    let s = super::LiveSession::spawn(&fake, &dir.join("mcp.json"), crate::web_pages::Web::Off, tx).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while !dir.join("said").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let turn = s.turn();
    assert_eq!(std::fs::read_to_string(dir.join("said")).unwrap(), format!("{turn} {}", crate::mcp_bridge::run_id()));
    assert!(turn != 0 && !crate::mcp_bridge::turn_stopped(turn), "its calls are applied while it runs");
    // It asked before a delete, and the card is open as Live goes.
    let (reply, answer) = std::sync::mpsc::channel();
    {
        let _t = crate::ai_journal::Applying::new(Some(turn));
        crate::ai_ask::park("delete_note", serde_json::json!({ "id_or_slug": "1" }), "Delete it?".into(), reply).expect("parked");
    }
    drop(s);
    assert!(crate::mcp_bridge::turn_stopped(turn), "refused once it has ended");
    assert!(crate::ai_ask::question().is_none(), "and its card is closed");
    let kept = answer.try_recv().unwrap().unwrap();
    assert!(kept[0]["text"].as_str().unwrap().contains("kept"), "{kept:?}");
}
