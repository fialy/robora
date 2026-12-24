//! The phone's side of the AI relay (ios-chat.md §1.1, step 3): asking
//! the paired Mac's AI, over the same address, token and pinning as sync
//! (`HttpTransport`). Plain calls, no state: the engine keeps the turn.

use super::{HttpTransport, json_of, status_error};
use crate::{PROTOCOL, PROTOCOL_HEADER};
use learning_skills_requests::Fetch as _;
use learning_skills_sync::TransportError;
use serde_json::{Value, json};

/// The phone's line in its chat, as the relay takes it (2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayLine {
    pub chat: String,
    pub line: String,
    pub hlc: String,
}

/// One event of a turn, as the Mac sent it.
#[derive(Clone, Debug, PartialEq)]
pub enum TurnEvent {
    /// A piece of the reply.
    Text(String),
    /// A tool step: its name, and its plain words when the Mac had them.
    Tool { name: String, label: Option<String> },
    /// The Mac asks before a change: yes or no, here or on the Mac.
    Ask { id: u64, words: String, delete: bool },
    /// That question was answered (here or on the Mac) or timed out.
    Asked { id: u64 },
    Error(String),
    /// The rest of the reply is too long for the relay: it comes by sync.
    Truncated,
    Done,
}

/// Why the relay didn't do what was asked.
#[derive(Clone, Debug, PartialEq)]
pub enum RelayError {
    /// The Mac couldn't be reached, or answered in a way sync would
    /// (unauthorized, update the app, try later): as sync says it.
    Transport(TransportError),
    /// The Mac refused, with its code and its plain words (`busy`,
    /// `relay_off`, `no_ai`, `chat_gone`, `line_conflict`, …).
    Refused { status: u16, code: String, message: String },
}

impl HttpTransport {
    fn relay_err(&self, e: ureq::Error) -> RelayError {
        match e {
            ureq::Error::Status(status, resp) if matches!(status, 400 | 403 | 404 | 409 | 410 | 413) => {
                let body = json_of(resp).unwrap_or(Value::Null);
                let field = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
                match (field("error"), field("message")) {
                    // An unpaired phone's 401/403 has no relay code: sync's.
                    (Some(code), Some(message)) if status != 403 || code != "forbidden" => RelayError::Refused { status, code, message },
                    _ => RelayError::Transport(status_error(status, &body, None)),
                }
            }
            e => RelayError::Transport(self.err(e)),
        }
    }

    /// What the Mac's `hello` says of its AI: its provider while the relay
    /// is on and this phone is paired; `None`, no AI for the phone.
    pub fn relay_ai(&self) -> Result<Option<String>, TransportError> {
        let r = self.agent.get(&self.url("/v1/hello")?).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(|e| self.err(e))?;
        let v = json_of(r)?;
        Ok(v.pointer("/ai/relay").and_then(Value::as_bool).filter(|r| *r).and(v.pointer("/ai/provider")).and_then(Value::as_str).map(str::to_string))
    }

    /// Start a turn: `message`, about note `note`, in the phone's chat
    /// (`line`) or, with none, a new one on the Mac. The turn's number.
    pub fn relay_start(&self, message: &str, note: Option<&str>, line: Option<&RelayLine>) -> Result<u64, RelayError> {
        let url = self.url("/v1/ai/turns").map_err(RelayError::Transport)?;
        let mut body = json!({ "message": message, "note": note });
        if let Some(l) = line {
            body["chat"] = json!(l.chat);
            body["line"] = json!(l.line);
            body["hlc"] = json!(l.hlc);
        }
        let r = self
            .agent
            .post(&url)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .fetch_json(body)
            .map_err(|e| self.relay_err(e))?;
        json_of(r).map_err(RelayError::Transport)?.get("turn").and_then(Value::as_u64).ok_or_else(|| RelayError::Transport(TransportError::Permanent("bad answer: no turn".into())))
    }

    /// The turn's events after number `after`, waiting up to the hub's
    /// long poll for a first one; `true`: the turn is over.
    pub fn relay_events(&self, turn: u64, after: u64) -> Result<(Vec<(u64, TurnEvent)>, bool), RelayError> {
        let url = self.url(&format!("/v1/ai/turns/{turn}/events")).map_err(RelayError::Transport)?;
        // The long poll outlasts the usual read timeout: the picture agent's.
        let r = self
            .files
            .get(&url)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .query("after", &after.to_string())
            .fetch()
            .map_err(|e| self.relay_err(e))?;
        let v = json_of(r).map_err(RelayError::Transport)?;
        let events = v.get("events").and_then(Value::as_array).into_iter().flatten().filter_map(event_of).collect();
        Ok((events, v.get("done").and_then(Value::as_bool).unwrap_or(false)))
    }

    /// Stop the turn. `false`: it isn't running any more.
    pub fn relay_stop(&self, turn: u64) -> Result<bool, RelayError> {
        self.relay_post(&format!("/v1/ai/turns/{turn}/stop"), json!({}))
    }

    /// Answer the Mac's question `ask`. `false`: it was answered already,
    /// on the Mac or here, or timed out.
    pub fn relay_answer(&self, ask: u64, yes: bool) -> Result<bool, RelayError> {
        self.relay_post(&format!("/v1/ai/asks/{ask}"), json!({ "yes": yes }))
    }

    fn relay_post(&self, path: &str, body: Value) -> Result<bool, RelayError> {
        let url = self.url(path).map_err(RelayError::Transport)?;
        match self
            .agent
            .post(&url)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .fetch_json(body)
            .map_err(|e| self.relay_err(e))
        {
            Ok(_) => Ok(true),
            Err(RelayError::Refused { status: 404 | 410, .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// One event's JSON (`relay::RelayEvent::to_json`); an unknown kind (a
/// newer Mac) is skipped.
fn event_of(v: &Value) -> Option<(u64, TurnEvent)> {
    let n = v.get("n")?.as_u64()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let e = match v.get("kind")?.as_str()? {
        "text" => TurnEvent::Text(s("text")?),
        "tool" => TurnEvent::Tool { name: s("text")?, label: s("label") },
        "ask" => TurnEvent::Ask { id: v.get("id")?.as_u64()?, words: s("words")?, delete: v.get("delete").and_then(Value::as_bool).unwrap_or(false) },
        "asked" => TurnEvent::Asked { id: v.get("id")?.as_u64()? },
        "error" => TurnEvent::Error(s("text")?),
        "truncated" => TurnEvent::Truncated,
        "done" => TurnEvent::Done,
        _ => return None,
    };
    Some((n, e))
}
