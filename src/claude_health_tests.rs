//! Each documented failure in Claude Code's stream maps to one panel
//! state, from fields only, never from words. The fixtures follow the
//! shapes in code.claude.com/docs/en/headless and agent-sdk/typescript
//! (read 2026-12-22); none is a captured run, and none carries text the
//! mapping could match.

use super::{ApiError, Health, PanelState, TOOLS_DIDNT_LOAD, health_of, shown_error};
use serde_json::{Value, json};

fn init(servers: Value) -> Value {
    json!({ "type": "system", "subtype": "init", "session_id": "s", "apiKeySource": "none", "claude_code_version": "2.1.355",
            "tools": [], "mcp_servers": servers, "capabilities": ["interrupt_receipt_v1"] })
}
fn ours(status: &str) -> Value {
    json!([{ "name": "learning-skills-app", "status": status }])
}
fn retry(error: &str) -> Value {
    json!({ "type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10, "retry_delay_ms": 500, "error_status": 401, "error": error, "session_id": "s" })
}
fn assistant_error(error: &str) -> Value {
    json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "SYNC TEST words never read" }] }, "error": error, "session_id": "s" })
}
fn result(is_error: bool) -> Value {
    json!({ "type": "result", "subtype": "success", "is_error": is_error, "result": "SYNC TEST words never read", "session_id": "s" })
}
fn state(lines: &[Value]) -> PanelState {
    health_of(lines.iter()).state()
}

#[test]
fn a_normal_turn_is_fine() {
    assert_eq!(state(&[init(ours("connected")), result(false)]), PanelState::Fine);
}

#[test]
fn a_sign_in_failure_says_not_signed_in() {
    // On a retry, or on the assistant's message, and whatever the result says.
    assert_eq!(state(&[init(ours("connected")), retry("authentication_failed"), result(true)]), PanelState::NotSignedIn);
    assert_eq!(state(&[init(ours("connected")), assistant_error("authentication_failed"), result(true)]), PanelState::NotSignedIn);
}

#[test]
fn account_problems_are_named() {
    for (e, want) in [("oauth_org_not_allowed", ApiError::OrgNotAllowed), ("account_on_hold", ApiError::AccountOnHold), ("billing_error", ApiError::Billing)] {
        assert_eq!(state(&[init(ours("connected")), retry(e), result(true)]), PanelState::Account(want), "{e}");
    }
}

#[test]
fn a_limit_is_its_own_state() {
    assert_eq!(state(&[init(ours("connected")), retry("rate_limit"), result(true)]), PanelState::Limit);
}

#[test]
fn our_server_not_loaded_is_never_a_silent_turn() {
    for status in ["failed", "needs-auth", "disabled"] {
        assert_eq!(state(&[init(ours(status)), result(false)]), PanelState::OurToolsMissing, "{status}");
        assert!(health_of([&init(ours(status))]).stop_now(), "{status}: stopped at init");
    }
    assert!(!health_of([&init(ours("connected"))]).stop_now());
    // Missing from the list, or skipped by config validation.
    assert_eq!(state(&[init(json!([])), result(false)]), PanelState::OurToolsMissing);
    let mut skipped = init(json!([]));
    skipped["mcp_server_errors"] = json!([{ "name": "learning-skills-app", "type": "invalid_config", "message": "x" }]);
    assert_eq!(state(&[skipped, result(false)]), PanelState::OurToolsMissing);
    // Someone else's server failing is not ours.
    let other = json!([{ "name": "learning-skills-app", "status": "connected" }, { "name": "theirs", "status": "failed" }]);
    assert_eq!(state(&[init(other), result(false)]), PanelState::Fine);
}

#[test]
fn an_error_result_with_no_named_cause_is_a_plain_error() {
    assert_eq!(state(&[init(ours("connected")), result(true)]), PanelState::Error);
    let mut ended = result(true);
    ended["subtype"] = json!("error_during_execution");
    assert_eq!(state(&[init(ours("connected")), ended]), PanelState::Error);
}

#[test]
fn unknown_values_are_a_plain_error_never_a_crash_or_a_success() {
    let mut odd = init(ours("connected"));
    odd["capabilities"] = json!(["something_new_v9"]);
    assert_eq!(state(&[odd.clone(), retry("a_new_error_kind"), result(true)]), PanelState::Error);
    // An unknown error and then a result that claims success: still not fine.
    assert_eq!(state(&[odd, assistant_error("a_new_error_kind"), result(false)]), PanelState::Error);
    // Lines of no known shape are ignored.
    assert_eq!(state(&[json!(null), json!({ "type": 3 }), init(ours("connected")), result(false)]), PanelState::Fine);
}

#[test]
fn a_retry_that_recovered_is_fine() {
    // Overloaded, retried, then answered: the turn is fine.
    assert_eq!(state(&[init(ours("connected")), retry("overloaded"), result(false)]), PanelState::Fine);
}

#[test]
fn nothing_is_decided_by_text() {
    // Words that once meant "signed out" decide nothing now.
    let mut r = result(true);
    r["result"] = json!("Invalid API key \u{b7} Please run /login");
    assert_eq!(state(&[init(ours("connected")), r]), PanelState::Error);
}

#[test]
fn the_first_named_cause_wins_until_the_end() {
    let mut h = Health::default();
    for l in [init(ours("connected")), retry("authentication_failed"), retry("rate_limit"), result(true)] {
        h.see(&l);
    }
    assert_eq!(h.state(), PanelState::NotSignedIn);
}

/// A status this version doesn't know (a later Claude Code's
/// "connecting", say) is ignored, as the docs ask: the turn goes on, as
/// with pending, and is judged at its end. Stopping would break every
/// turn on that version.
#[test]
fn an_unknown_status_carries_on() {
    assert!(!health_of([&init(ours("connecting"))]).stop_now());
    assert_eq!(state(&[init(ours("connecting")), result(false)]), PanelState::Fine);
    assert_eq!(state(&[init(ours("connecting")), result(true)]), PanelState::OurToolsMissing);
}

/// Pending at init: -p waits for it, so the turn goes on. Only a turn that
/// then fails with no other cause says the tools never came.
#[test]
fn a_pending_server_carries_on() {
    assert!(!health_of([&init(ours("pending"))]).stop_now());
    assert_eq!(state(&[init(ours("pending")), result(false)]), PanelState::Fine);
    assert_eq!(state(&[init(ours("pending")), result(true)]), PanelState::OurToolsMissing);
    assert_eq!(state(&[init(ours("pending")), retry("authentication_failed"), result(true)]), PanelState::NotSignedIn);
}

/// With fields, they decide the words; with none (an older Claude Code),
/// the old words still tell a sign-in failure.
#[test]
fn a_structured_cause_always_beats_the_text() {
    let login = "Invalid API key \u{b7} Please run /login";
    let signed_out = crate::helper_check::sign_in_words(Some(false));
    // Fields: a limit stays a limit, and an error's words are only shown.
    let limit = shown_error(&PanelState::Limit, true, login, Some(false));
    assert!(limit.contains("usage limit"), "{limit}");
    assert_eq!(shown_error(&PanelState::Error, true, login, Some(false)), login);
    assert_eq!(shown_error(&PanelState::NotSignedIn, true, "anything", Some(false)), signed_out);
    assert_eq!(shown_error(&PanelState::OurToolsMissing, true, "x", None), TOOLS_DIDNT_LOAD);
    // No fields at all: the words are the fallback.
    assert_eq!(shown_error(&PanelState::Error, false, login, Some(false)), signed_out);
    assert_eq!(shown_error(&PanelState::Error, false, "claude: something broke", None), "claude: something broke");
    // Whether a turn had fields.
    assert!(!health_of([&result(true)]).structured());
    assert!(health_of([&init(ours("connected")), &result(true)]).structured());
    assert!(health_of([&retry("rate_limit")]).structured());
}
