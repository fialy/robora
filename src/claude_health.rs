//! What Claude Code's stream says went wrong, from its documented fields
//! only (claude-bare-ready.md): never from the words of an error, which
//! change between versions and languages.
//!
//! Fields (code.claude.com/docs/en/headless and agent-sdk/typescript, read
//! 2026-12-22, Claude Code 2.1.355):
//! - `system`/`init`: `mcp_servers` (`name`, `status`: connected, failed,
//!   needs-auth, pending, disabled) and `mcp_server_errors` (config entries
//!   skipped, each with `name`);
//! - `system`/`api_retry` and an `assistant` message: `error`, one of
//!   authentication_failed, oauth_org_not_allowed, account_on_hold,
//!   billing_error, rate_limit, overloaded, invalid_request,
//!   model_not_found, server_error, max_output_tokens,
//!   cloud_credential_error, unknown;
//! - `result`: `is_error` (true on any failed run, even with subtype
//!   "success").

use serde_json::Value;

/// Our MCP server's name in the config the app writes.
pub const OUR_SERVER: &str = "learning-skills-app";

/// A documented `error` value the panel says something about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    SignIn,
    OrgNotAllowed,
    AccountOnHold,
    Billing,
    RateLimit,
    /// Passing trouble a retry may get past (overloaded, server_error…).
    Passing,
    /// Any other value, known or not.
    Other(String),
}

impl ApiError {
    pub fn of(error: &str) -> ApiError {
        match error {
            "authentication_failed" => ApiError::SignIn,
            "oauth_org_not_allowed" => ApiError::OrgNotAllowed,
            "account_on_hold" => ApiError::AccountOnHold,
            "billing_error" => ApiError::Billing,
            "rate_limit" => ApiError::RateLimit,
            "overloaded" | "server_error" => ApiError::Passing,
            other => ApiError::Other(other.to_string()),
        }
    }
}

/// What the panel shows for a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelState {
    Fine,
    NotSignedIn,
    /// Signed in, but the account can't be used here.
    Account(ApiError),
    Limit,
    /// The app's own MCP server didn't load: never a turn without tools.
    OurToolsMissing,
    /// It failed, and no field says why.
    Error,
}

/// Our server as init found it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Ours {
    /// No init seen.
    #[default]
    Unseen,
    Connected,
    /// Still starting: `-p` waits for it (up to MCP_TIMEOUT), so the turn
    /// goes on.
    Pending,
    /// failed, needs-auth, disabled, absent, or skipped by config checks.
    /// (An unknown status counts as `Pending`.)
    Failed,
}

/// One turn's stream, seen line by line.
#[derive(Clone, Debug, Default)]
pub struct Health {
    ours: Ours,
    /// An init or an `error` field came: the fields decide, not words.
    structured: bool,
    /// The first error a retry or a message named.
    named: Option<ApiError>,
    /// The result's `is_error`; `None` until it comes.
    ended_in_error: Option<bool>,
}

impl Health {
    /// Takes in one stream line; lines of any other shape are ignored.
    pub fn see(&mut self, v: &Value) {
        let field = |k: &str| v.get(k).and_then(Value::as_str);
        match (field("type"), field("subtype")) {
            (Some("system"), Some("init")) => {
                self.structured = true;
                let status = v
                    .get("mcp_servers")
                    .and_then(Value::as_array)
                    .and_then(|servers| servers.iter().find(|s| s.get("name").and_then(Value::as_str) == Some(OUR_SERVER)))
                    .and_then(|s| s.get("status").and_then(Value::as_str));
                let skipped = v.get("mcp_server_errors").and_then(Value::as_array).is_some_and(|errors| errors.iter().any(|e| e.get("name").and_then(Value::as_str) == Some(OUR_SERVER)));
                self.ours = match status {
                    _ if skipped => Ours::Failed,
                    Some("connected") => Ours::Connected,
                    Some("failed" | "needs-auth" | "disabled") | None => Ours::Failed,
                    // pending, or a status this version doesn't know: the
                    // docs say to ignore those, so the turn goes on and is
                    // judged at its end.
                    Some(_) => Ours::Pending,
                };
            }
            (Some("system"), Some("api_retry")) | (Some("assistant"), _) => {
                if let Some(e) = field("error") {
                    self.structured = true;
                    self.name(ApiError::of(e));
                }
            }
            (Some("result"), _) => {
                self.ended_in_error = v.get("is_error").and_then(Value::as_bool);
            }
            _ => {}
        }
    }

    /// The first cause named wins; passing trouble names none, since a
    /// retry may get past it.
    fn name(&mut self, e: ApiError) {
        if self.named.is_none() && e != ApiError::Passing {
            self.named = Some(e);
        }
    }

    /// The panel's state for what was seen. A named cause counts unless
    /// the run then ended well (a retry got past it); a value nobody
    /// knows counts always, so it's never taken for a success.
    pub fn state(&self) -> PanelState {
        let recovered = self.ended_in_error == Some(false);
        match &self.named {
            Some(ApiError::Other(_)) => return PanelState::Error,
            Some(ApiError::SignIn) if !recovered => return PanelState::NotSignedIn,
            Some(e @ (ApiError::OrgNotAllowed | ApiError::AccountOnHold | ApiError::Billing)) if !recovered => return PanelState::Account(e.clone()),
            Some(ApiError::RateLimit) if !recovered => return PanelState::Limit,
            _ => {}
        }
        // Pending at init and then a failed turn with no other cause: the
        // tools never came (no documented line says how a pending server
        // ended up, so a turn that went well is taken as fine).
        let pending_failed = self.ours == Ours::Pending && self.ended_in_error == Some(true);
        if self.ours == Ours::Failed || pending_failed {
            PanelState::OurToolsMissing
        } else if self.ended_in_error == Some(true) {
            PanelState::Error
        } else {
            PanelState::Fine
        }
    }
}

impl Health {
    /// Init said our server won't be there: stop the turn now, rather than
    /// let it run without the app's tools.
    pub fn stop_now(&self) -> bool {
        self.ours == Ours::Failed
    }

    /// Whether any field spoke: an init, or an `error`. Without one (an
    /// older Claude Code), the error's words are all there is.
    pub fn structured(&self) -> bool {
        self.structured
    }
}

impl Health {
    /// Live's next turn in the same session: init came once, at the start,
    /// so what it found stays; the rest is the new turn's.
    pub fn next_turn(&mut self) {
        self.named = None;
        self.ended_in_error = None;
    }
}

/// What the turn stopped with when init said our tools won't load.
pub const TOOLS_DIDNT_LOAD: &str = "The app\u{2019}s own tools didn\u{2019}t load in Claude Code, so it stopped before answering. Quit and reopen the app; if it happens again, use Copy Details.";

/// The words for a failed Claude turn. With fields, they decide; with
/// none (`structured` false, an older Claude Code than 2.1.355, the version
/// these fields were read from), the old match on the error's words is the
/// only way to tell a sign-in failure (`helper_check::sign_in_failure`).
pub fn shown_error(state: &PanelState, structured: bool, error: &str, signed_in: Option<bool>) -> String {
    use crate::helper_check::sign_in_words;
    if !structured {
        return if crate::helper_check::sign_in_failure(error) { sign_in_words(signed_in) } else { error.to_string() };
    }
    match state {
        PanelState::NotSignedIn => sign_in_words(signed_in),
        PanelState::Account(ApiError::OrgNotAllowed) => "Your Claude organisation doesn\u{2019}t allow Claude Code to be used here.".into(),
        PanelState::Account(ApiError::AccountOnHold) => "Your Claude account is on hold, so Claude Code can\u{2019}t answer.".into(),
        PanelState::Account(_) => "Claude Code stopped on a billing problem with your Claude account.".into(),
        PanelState::Limit => "You\u{2019}ve reached Claude\u{2019}s usage limit. Try again later.".into(),
        PanelState::OurToolsMissing => TOOLS_DIDNT_LOAD.into(),
        PanelState::Error | PanelState::Fine => error.to_string(),
    }
}

/// A whole turn's lines, seen in order.
#[cfg(test)]
pub fn health_of<'a>(lines: impl IntoIterator<Item = &'a Value>) -> Health {
    let mut h = Health::default();
    for l in lines {
        h.see(l);
    }
    h
}

#[cfg(test)]
#[path = "claude_health_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "claude_health_run_tests.rs"]
mod run_tests;
