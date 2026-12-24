//! Claude Code signed in or not, before sending (claude-sign-in.md, steps
//! 1 and 2), with a fake `claude`: a script that answers `auth status`
//! and `--version` as the real one does. Never the real `claude`.

use super::{
    AUTH_WAIT, Helper, SIGNED_OUT_HELP, SIGN_IN_GONE, auth_status, claude_state, claude_version, logged_in, sign_in_failure, sign_in_words,
    state_line,
};
use crate::app::Provider;
use std::path::PathBuf;

/// `claude_state` notes the version and the sign-in for the whole app:
/// the tests that call it take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

const EMAIL: &str = "someone@example.org";
const ORG: &str = "Someone's Organisation";

/// A fake `claude` in a folder of its own: `auth status` prints `auth`
/// (after `wait` seconds), `--version` prints `version`.
fn fake(name: &str, auth: &str, wait: u32, version: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lsk-claude-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("auth.txt"), auth).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = auth ] && [ \"$2\" = status ]; then sleep {wait}; cat '{}'; exit 0; fi\nif [ \"$1\" = --version ]; then echo '{version}'; exit 0; fi\necho \"error: unknown command '$1'\" >&2; exit 1\n",
        dir.join("auth.txt").display()
    );
    let p = dir.join("claude");
    std::fs::write(&p, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn status(logged: bool) -> String {
    format!(r#"{{"loggedIn": {logged}, "authMethod": "claude.ai", "apiProvider": "firstParty", "email": "{EMAIL}", "orgName": "{ORG}"}}"#)
}

#[test]
fn only_logged_in_is_read() {
    assert_eq!(logged_in(&status(false)), Some(false));
    assert_eq!(logged_in(&status(true)), Some(true));
    assert_eq!(logged_in("Logged in as someone"), None, "not JSON: unknown");
    assert_eq!(logged_in(r#"{"authMethod": "x"}"#), None, "no loggedIn: unknown");
}

/// 1. Not signed in: the state line, the help, sending held back.
#[test]
fn signed_out_is_said_and_holds_sending_back() {
    let _turn = turn();
    let claude = fake("out", &status(false), 0, "2.1.353 (Claude Code)");
    assert_eq!(auth_status(&claude, AUTH_WAIT), Some(false));
    let h = claude_state(Some(claude.clone()), true);
    assert_eq!(h, Helper::ClaudeSignedOut);
    let line = state_line(Provider::Claude, &h);
    assert_eq!(line.text(), "Claude Code \u{b7} not signed in");
    assert_eq!(line.help.as_deref(), Some(SIGNED_OUT_HELP));
    assert_eq!(SIGNED_OUT_HELP, "Open Terminal, run `claude`, and sign in. Then come back.");
    assert!(line.missing && h.send_blocked().is_some());
    // Signed in since: ready.
    std::fs::write(claude.with_file_name("auth.txt"), status(true)).unwrap();
    assert_eq!(claude_state(Some(claude), true), Helper::Ready);
}

/// 2. Garbage, a time-out, an unknown command: nothing is held back.
#[test]
fn an_answer_we_can_t_read_holds_nothing_back() {
    let _turn = turn();
    let garbage = fake("garbage", "Logged in. Have a nice day!", 0, "x");
    assert_eq!(auth_status(&garbage, AUTH_WAIT), None);
    assert_eq!(claude_state(Some(garbage), true), Helper::Ready);
    let slow = fake("slow", &status(false), 5, "x");
    let t = std::time::Instant::now();
    assert_eq!(auth_status(&slow, std::time::Duration::from_millis(300)), None);
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "it doesn't wait for it: {:?}", t.elapsed());
    // An older Claude Code without `auth status`.
    let old = fake("old", "", 0, "x");
    std::fs::write(&old, "#!/bin/sh\necho \"error: unknown command 'auth'\" >&2\nexit 1\n").unwrap();
    assert_eq!(auth_status(&old, AUTH_WAIT), None);
    assert_eq!(claude_state(Some(old), true), Helper::Ready);
    // Not installed stays not installed.
    assert_eq!(claude_state(None, true), Helper::ClaudeMissing);
}

/// 3. The email and organisation go nowhere: not in the state, the line,
/// the version or Copy Details.
#[test]
fn the_email_and_organisation_go_nowhere() {
    let _turn = turn();
    let claude = fake("email", &status(false), 0, "2.1.353 (Claude Code)");
    let h = claude_state(Some(claude.clone()), true);
    let version = claude_version(&claude).unwrap_or_default();
    let details = crate::feedback::details("Claude Code", "Invalid API key \u{b7} Please run /login");
    let everything = format!("{h:?} {:?} {version} {details} {}", state_line(Provider::Claude, &h), super::noted_version().unwrap_or_default());
    assert!(!everything.contains(EMAIL) && !everything.contains("someone") && !everything.contains(ORG), "{everything}");
}

/// Step 2: the version is noted, and Copy Details names it.
#[test]
fn the_version_is_noted_and_copied() {
    let _turn = turn();
    let claude = fake("version", &status(true), 0, "2.1.353 (Claude Code)");
    assert_eq!(claude_version(&claude).as_deref(), Some("2.1.353 (Claude Code)"));
    claude_state(Some(claude), true);
    assert_eq!(super::noted_version().as_deref(), Some("2.1.353 (Claude Code)"));
    assert!(super::claude_details("A Claude turn", "boom").contains("Claude Code 2.1.353 (Claude Code)"));
    // Odd output is cut and kept to plain characters.
    let odd = fake("odd", &status(true), 0, "2.1.353\u{1b}[31m; rm -rf ~ $(x)");
    assert_eq!(claude_version(&odd).as_deref(), Some("2.1.35331m rm -rf (x)"));
}

/// 4. A turn that fails on sign-in: plain words, not the raw error.
#[test]
fn a_sign_in_failure_has_plain_words() {
    for raw in ["Invalid API key \u{b7} Please run /login", "Not logged in \u{b7} Please run /login", "OAuth token has expired. Please obtain a new token or refresh your existing token.", "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\"}}"] {
        assert!(sign_in_failure(raw), "{raw}");
    }
    for raw in ["API Error: 529 Overloaded", "Claude Code isn't installed", "The note \u{201C}login\u{201D} wasn't found"] {
        assert!(!sign_in_failure(raw), "{raw}");
    }
    assert_eq!(sign_in_words(Some(false)), format!("Claude Code isn\u{2019}t signed in. {SIGNED_OUT_HELP}"));
    assert_eq!(sign_in_words(None), format!("Claude Code isn\u{2019}t signed in. {SIGNED_OUT_HELP}"));
    // Signed in by its own account, yet the turn fails on sign-in.
    assert_eq!(sign_in_words(Some(true)), SIGN_IN_GONE);
    assert!(SIGN_IN_GONE.starts_with("This version of Claude Code no longer uses your sign-in here."));
}

fn open(cx: &mut gpui::TestAppContext) -> (gpui::Entity<crate::app::Workspace>, &mut gpui::VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

/// The helper's state once the check (on another thread) is back.
fn checked(ws: &gpui::Entity<crate::app::Workspace>, cx: &mut gpui::VisualTestContext) -> Helper {
    let t = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        let h = ws.read_with(cx, |ws, _| ws.helper.1.clone());
        if h != Helper::Checking {
            return h;
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "waited too long");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The empty panel says so, with Check Again; signed in since, Check
/// Again clears it.
#[gpui::test]
fn the_panel_says_not_signed_in_until_check_again_finds_it_signed_in(cx: &mut gpui::TestAppContext) {
    let _turn = turn();
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("claude-signed-out");
    let claude = fake("panel", &status(false), 0, "2.1.353 (Claude Code)");
    super::set_fake_claude(Some(claude.clone()));
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.chat.update(cx, |c, _| c.provider = Provider::Claude);
        ws.check_helper(cx);
    });
    assert_eq!(checked(&ws, cx), Helper::ClaudeSignedOut);
    assert!(cx.debug_bounds("agent-check-again").is_some());
    std::fs::write(claude.with_file_name("auth.txt"), status(true)).unwrap();
    let b = cx.debug_bounds("agent-check-again").unwrap();
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    let t = std::time::Instant::now();
    while ws.read_with(cx, |ws, _| ws.helper.1.clone()) != Helper::Ready {
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "still {:?}", ws.read_with(cx, |ws, _| ws.helper.1.clone()));
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("agent-check-again").is_none());
    super::set_fake_claude(None);
}

/// A turn that fails on sign-in shows the plain words; Copy Details has
/// the raw error.
#[gpui::test]
fn a_turn_that_fails_on_sign_in_says_it_plainly(cx: &mut gpui::TestAppContext) {
    use crate::agent_panel::{ClaudeEvent, Line};
    use crate::chat::RunEvent;
    let _dir = crate::persistence::TestDir::new("claude-turn-sign-in");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("Hello?", cx);
        ws.send_agent_message(window, cx);
    });
    let raw = "Invalid API key \u{b7} Please run /login";
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: raw.into(), is_error: true, session: None, resume_failed: false })).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let (log, details) = ws.read_with(cx, |ws, cx| (ws.chat.read(cx).agent_log.clone(), ws.chat.read(cx).error_details.clone()));
    let (i, shown) = log.iter().enumerate().find_map(|(i, l)| if let Line::Error(t) = l { Some((i, t.clone())) } else { None }).expect("an error line");
    assert!(shown == sign_in_words(None) || shown == SIGN_IN_GONE, "{shown}");
    assert!(!shown.contains("/login"));
    assert!(details.get(&i).is_some_and(|d| d.contains(raw)), "{details:?}");
}

/// docs/RELEASE-CHECK.md's command line is the app's own (`claude_command`).
/// The public repository leaves `docs/` and `CLAUDE.md` out: with both
/// gone there is nothing to check. With either here, the file must be.
#[test]
fn the_release_check_uses_our_command_line() {
    let here = |name: &str| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name).exists();
    if !here("docs") && !here("CLAUDE.md") {
        return;
    }
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/RELEASE-CHECK.md")).unwrap();
    let cmd = crate::chat::claude_command("claude".as_ref(), "Say hi", "mcp.json".as_ref(), ".".as_ref(), crate::web_pages::Web::Off);
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
    let line = doc.lines().find(|l| l.trim_start().starts_with("claude -p")).expect("the command line");
    // As a shell takes it: JSON in single quotes, spaces or nothing in double.
    let quoted = |a: &str| if a.contains('"') { format!("'{a}'") } else if a.is_empty() || a.contains(' ') { format!("\"{a}\"") } else { a.to_string() };
    assert_eq!(line.trim(), format!("claude {}", args.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ")));
}

/// With the stream's fields, they choose the words: a usage limit is said
/// as one even when the error's text reads like a sign-in failure.
#[gpui::test]
fn a_turns_fields_choose_its_error_words(cx: &mut gpui::TestAppContext) {
    use crate::agent_panel::{ClaudeEvent, Line};
    use crate::chat::RunEvent;
    use crate::claude_health::PanelState;
    let _dir = crate::persistence::TestDir::new("claude-turn-fields");
    let (ws, cx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text("SYNC TEST hello?", cx);
        ws.send_agent_message(window, cx);
    });
    let raw = "Invalid API key \u{b7} Please run /login";
    tx.send_blocking(RunEvent::Health { state: PanelState::Limit, structured: true }).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: raw.into(), is_error: true, session: None, resume_failed: false })).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    cx.run_until_parked();
    let log = ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone());
    let shown = log.iter().find_map(|l| if let Line::Error(t) = l { Some(t.clone()) } else { None }).expect("an error line");
    assert!(shown.contains("usage limit"), "{shown}");
}

/// Not signed in: the assistants that are set up, as choices under Check
/// Again (Claude Code never among them); choosing one chooses it.
#[gpui::test]
fn signed_out_offers_the_assistants_that_are_set_up(cx: &mut gpui::TestAppContext) {
    let _turn = turn();
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("claude-signed-out-others");
    let claude = fake("others", &status(false), 0, "2.1.353 (Claude Code)");
    super::set_fake_claude(Some(claude));
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.assistants_found = crate::assistants::Found { claude: true, ollama: true, local: false };
        ws.chat.update(cx, |c, _| c.provider = Provider::Claude);
        ws.check_helper(cx);
    });
    assert_eq!(checked(&ws, cx), Helper::ClaudeSignedOut);
    assert!(cx.debug_bounds("agent-check-again").is_some());
    assert!(cx.debug_bounds("signed-out-others").is_some(), "{}", crate::assistants::OTHERS_READY);
    assert!(cx.debug_bounds("signed-out-ollama").is_some(), "Ollama is set up");
    assert!(cx.debug_bounds("signed-out-local").is_none(), "nothing found for the AI on this Mac");
    assert!(cx.debug_bounds("signed-out-claude").is_none(), "never Claude Code itself");
    assert!(cx.debug_bounds("signed-out-settings").is_none());
    // No starter prompts: they couldn't be sent, and they'd read as more
    // assistants in the list.
    assert!(cx.debug_bounds("agent-chip-0").is_none(), "starter prompts while signed out");
    let b = cx.debug_bounds("signed-out-ollama").unwrap();
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).provider), Provider::Ollama);
    assert!(cx.debug_bounds("agent-chip-0").is_some(), "the starter prompts are back with Ollama");
    super::set_fake_claude(None);
}

/// Not signed in and nothing else set up: today's words and Check Again,
/// and one line to Settings › AI.
#[gpui::test]
fn signed_out_with_nothing_else_points_to_settings(cx: &mut gpui::TestAppContext) {
    let _turn = turn();
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("claude-signed-out-alone");
    let claude = fake("alone", &status(false), 0, "2.1.353 (Claude Code)");
    super::set_fake_claude(Some(claude));
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| {
        ws.assistants_found = crate::assistants::Found { claude: true, ollama: false, local: false };
        ws.chat.update(cx, |c, _| c.provider = Provider::Claude);
        ws.check_helper(cx);
    });
    assert_eq!(checked(&ws, cx), Helper::ClaudeSignedOut);
    assert!(cx.debug_bounds("agent-check-again").is_some());
    assert!(cx.debug_bounds("signed-out-others").is_none());
    assert!(cx.debug_bounds("signed-out-settings").is_some(), "{}", crate::assistants::OTHERS_IN_SETTINGS);
    super::set_fake_claude(None);
}
