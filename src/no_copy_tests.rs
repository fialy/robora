//! Claude Code keeps no copy of the app's chats (claude-no-copy.md,
//! docs/design/claude-transcripts.md option 3): every run it starts is
//! told not to save its session, none resumes one, and a chat's earlier
//! turns go in the prompt instead.

use super::RunEvent;
use crate::agent_panel::{ClaudeEvent, Line};
use crate::app::Workspace;
use crate::web_pages::Web;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};

fn args(cmd: &std::process::Command) -> Vec<String> {
    cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// Every command the app builds to start Claude Code: a typed turn and
/// Live (web off, asked about and on), and naming a chat.
fn every_command() -> Vec<(String, std::process::Command)> {
    let (claude, mcp, dir) = (Path::new("/bin/claude"), Path::new("/tmp/mcp.json"), Path::new("/tmp"));
    let mut out = Vec::new();
    for web in [Web::Off, Web::Ask, Web::On] {
        out.push((format!("typed {web:?}"), super::claude_command(claude, "hi", mcp, dir, web)));
        out.push((format!("live {web:?}"), crate::live::live_command(claude, mcp, web)));
    }
    out.push(("name".into(), crate::chat_name::command(claude, "hi", dir)));
    out
}

/// Test 1: Every command saves no session and resumes none.
#[test]
fn every_command_keeps_no_session_and_resumes_none() {
    let _data = crate::persistence::TestDir::new("no-copy-args");
    for (what, cmd) in every_command() {
        let a = args(&cmd);
        assert_eq!(a.iter().filter(|x| *x == "--no-session-persistence").count(), 1, "{what}: {a:?}");
        assert!(!a.iter().any(|x| x == "--resume" || x.starts_with("--resume=") || x == "--continue" || x == "-c" || x == "-r"), "{what}: {a:?}");
    }
}

/// Test 2: Nothing changes how long Claude Code keeps sessions, nor where it
/// keeps them: its sweep would take his own sessions too.
#[test]
fn no_command_changes_claude_codes_retention() {
    let _data = crate::persistence::TestDir::new("no-copy-keep");
    for (what, cmd) in every_command() {
        let a = args(&cmd);
        assert!(!a.iter().any(|x| x.contains("cleanupPeriodDays")), "{what}: {a:?}");
        assert!(!a.iter().any(|x| x.starts_with("--settings") && x.contains('/')), "{what}: no settings file: {a:?}");
        assert!(!cmd.get_envs().any(|(k, _)| k == "CLAUDE_CONFIG_DIR"), "{what}");
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx)
}

/// One typed turn, answered by a fake run that names session `session`.
fn turn(ws: &Entity<Workspace>, ask: &str, reply: &str, session: &str, cx: &mut VisualTestContext) {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(ask, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Session(session.into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(reply.into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: reply.into(), is_error: false, session: Some(session.into()), resume_failed: false })).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
}

fn stored_session(id: i64) -> Option<String> {
    let c = crate::persistence::open().unwrap();
    learning_skills_store::chat::chat_session_in(&c, id)
}

/// Test 3 and 4: A chat's second turn sends the first one's question and
/// answer, as the one prompt it has, even when the chat once had a Claude
/// Code session; and the session a run names is never stored.
#[gpui::test]
fn the_history_goes_in_the_prompt_and_no_session_is_stored(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("no-copy");
    let (ws, cx) = open(cx);
    turn(&ws, "SYNC TEST what is a zebrafish?", "A small striped fish.", "s1", cx);
    let id = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat).expect("saved");
    assert_eq!(stored_session(id), None, "the run's session isn't stored");
    // A chat from an older version, with a session stored, opened again.
    let c = crate::persistence::open().unwrap();
    learning_skills_store::chat::set_chat_session_in(&c, id, Some("old")).unwrap();
    let lines = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.show_chat(Some(id), lines, None)));
    turn(&ws, "SYNC TEST and its colours?", "Blue and gold.", "s2", cx);
    let p = ws.read_with(cx, |ws, cx| ws.chat.read(cx).prompts.last().cloned().unwrap());
    assert!(p.contains("what is a zebrafish?") && p.contains("A small striped fish."), "the first turn goes along: {p}");
    assert_eq!(stored_session(id).as_deref(), Some("old"), "left as it was: neither read nor written");
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    assert!(log.iter().any(|l| matches!(l, Line::Assistant(t) if t == "Blue and gold.")), "{log:?}");
}

/// A fake `claude` that writes a transcript under its folder (its fake
/// HOME) unless it's told not to save the session; then answers once.
fn fake_claude(name: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("lsx-nocopy-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("claude");
    let home = dir.join("home");
    std::fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
keep=1
for a in "$@"; do [ "$a" = "--no-session-persistence" ] && keep=0; done
if [ $keep = 1 ]; then mkdir -p "{home}/.claude/projects/x" && echo '{{}}' > "{home}/.claude/projects/x/$$.jsonl"; fi
echo '{{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s1"}}'
"#,
            home = home.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, fake)
}

fn files_under(p: &Path) -> usize {
    std::fs::read_dir(p).map_or(0, |d| d.flatten().map(|e| if e.path().is_dir() { files_under(&e.path()) } else { 1 }).sum())
}

/// Test 5: A typed turn and a Live start, with a `claude` that keeps a
/// transcript unless told not to: no file under its HOME.
#[test]
fn a_typed_turn_and_live_leave_no_transcript() {
    let _data = crate::persistence::TestDir::new("no-copy-runs");
    let (dir, fake) = fake_claude("runs");
    let home = dir.join("home");
    // Typed.
    let f = fake.clone();
    let prompts = super::Prompts { fresh: "SYNC TEST fresh".into(), turn: None };
    let rx = super::run_claude(move || Some(f), dir.clone(), prompts, Default::default(), Web::Off);
    let mut replied = false;
    while let Ok(ev) = rx.recv_blocking() {
        replied |= matches!(ev, RunEvent::Claude(ClaudeEvent::Result { .. }));
    }
    assert!(replied, "the fake answered: it ran");
    assert_eq!(files_under(&home), 0, "typed: no transcript");
    // Live: started, one turn, closed.
    let (tx, rx) = async_channel::unbounded();
    let live = crate::live::LiveSession::spawn(&fake, &dir.join("mcp.json"), Web::Off, tx).unwrap();
    live.send_user("SYNC TEST hello");
    assert!(rx.recv_blocking().is_ok(), "the fake answered: it ran");
    drop(live);
    let t = std::time::Instant::now();
    while t.elapsed() < std::time::Duration::from_millis(300) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(files_under(&home), 0, "live: no transcript");
    let _ = std::fs::remove_dir_all(&dir);
}
