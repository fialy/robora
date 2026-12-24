//! The typed turn's run reads the fields: it stops at once when init says
//! our tools won't load, and says what the fields found before the result.

use crate::agent_panel::ClaudeEvent;
use crate::chat::{ChildHandle, Prompts, RunEvent};
use crate::claude_health::{PanelState, TOOLS_DIDNT_LOAD};
use std::time::{Duration, Instant};

fn fake(name: &str, lines: &[&str], then: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("lsk-health-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("claude");
    let body: String = lines.iter().map(|l| format!("echo '{l}'\n")).collect();
    std::fs::write(&fake, format!("#!/bin/sh\n{body}{then}\n")).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fake
}

fn events(fake: std::path::PathBuf) -> (Vec<RunEvent>, Duration) {
    let dir = fake.parent().unwrap().to_path_buf();
    let prompts = Prompts { fresh: "SYNC TEST".into(), turn: None };
    let t = Instant::now();
    let rx = crate::chat::run_claude(move || Some(fake), dir, prompts, ChildHandle::default(), crate::web_pages::Web::Off);
    let all: Vec<RunEvent> = std::iter::from_fn(|| rx.recv_blocking().ok()).collect();
    (all, t.elapsed())
}

const OURS_FAILED: &str = r#"{"type":"system","subtype":"init","session_id":"s","mcp_servers":[{"name":"learning-skills-app","status":"failed"}]}"#;
const OURS_UP: &str = r#"{"type":"system","subtype":"init","session_id":"s","mcp_servers":[{"name":"learning-skills-app","status":"connected"}]}"#;

#[test]
fn a_turn_whose_tools_failed_to_load_is_stopped_at_once() {
    let _d = crate::persistence::TestDir::new("health-tools-failed");
    // After init it would wait half a minute: it's stopped well before.
    let (ev, took) = events(fake("tools", &[OURS_FAILED], "sleep 30"));
    assert!(took < Duration::from_secs(10), "took {took:?}");
    assert!(matches!(ev.first(), Some(RunEvent::Health { state: PanelState::OurToolsMissing, structured: true })), "{:?}", ev.first().map(std::mem::discriminant));
    assert!(ev.iter().any(|e| matches!(e, RunEvent::Err(t) if t == TOOLS_DIDNT_LOAD)));
    assert!(!ev.iter().any(|e| matches!(e, RunEvent::Claude(ClaudeEvent::Result { .. }))));
}

#[test]
fn the_fields_verdict_comes_before_the_result() {
    let _d = crate::persistence::TestDir::new("health-before-result");
    let retry = r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"retry_delay_ms":1,"error_status":401,"error":"authentication_failed","session_id":"s"}"#;
    let result = r#"{"type":"result","subtype":"success","is_error":true,"result":"SYNC TEST","session_id":"s"}"#;
    let (ev, _) = events(fake("result", &[OURS_UP, retry, result], ""));
    let at = |f: fn(&RunEvent) -> bool| ev.iter().position(f);
    let health = at(|e| matches!(e, RunEvent::Health { state: PanelState::NotSignedIn, structured: true })).expect("a verdict");
    let res = at(|e| matches!(e, RunEvent::Claude(ClaudeEvent::Result { .. }))).expect("the result");
    assert!(health < res, "the verdict first");
}
