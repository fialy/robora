//! Ollama provider. One blocking POST to `/api/chat` per turn; if the
//! response carries `tool_calls`, dispatch them through our MCP tool
//! layer and loop until the model emits a plain assistant message.
//!
//! Scope: one-shot send path (parallel to `send_agent_message` → claude
//! subprocess). Streaming + live-mode wiring is the next slice.

use learning_skills_requests::Fetch as _;
use crate::mcp;
use serde_json::{Value, json};

pub const DEFAULT_HOST: &str = "http://127.0.0.1:11434";
pub const DEFAULT_MODEL: &str = "qwen3:8b";

/// Events emitted during one Ollama turn. Mirrors the `live::LiveEvent`
/// shape so the caller can reuse the same transcript rendering code.
#[derive(Debug, Clone)]
pub enum OllamaEvent {
    AssistantText(String),
    /// A tool call: its name and arguments.
    ToolCall(String, Value),
    Error(String),
    /// A failure in plain words, and the raw error for Copy Details.
    ErrorWithDetails(String, String),
    /// Turn finished; the updated history is handed back so the Workspace
    /// can store it for the next turn.
    Done(Vec<Value>),
}

/// Convert our MCP tool specs into Ollama's function-calling shape:
/// `{"type":"function","function":{"name","description","parameters"}}`.
fn ollama_tools() -> Vec<Value> {
    mcp::tool_specs_pub()
        .into_iter()
        .map(|spec| {
            json!({
                "type": "function",
                "function": {
                    "name": spec["name"].clone(),
                    "description": spec["description"].clone(),
                    "parameters": spec["inputSchema"].clone(),
                }
            })
        })
        .collect()
}

/// Nudge for Hermes/Qwen/Gemma etc.: these smaller models need a direct
/// "call a tool" prompt or they answer from imagination.
pub const SYSTEM_NUDGE: &str = "\n\n\
    You MUST use a tool to answer any question about the user's notes. \
    Do not guess, do not describe hypothetical notes. If the user asks what notes they have, call `list_notes`. \
    If they ask about a specific note, call `read_note`. If they ask about a topic, call `search`. \
    Only reply from your own knowledge when the user asks a generic question with no reference to their notes.";

/// `LSKILLS_DEBUG_OLLAMA=1`: print Ollama's whole answers to stderr, to
/// look into tool calls. Off otherwise: they carry your notes' text.
pub const DEBUG_ENV: &str = "LSKILLS_DEBUG_OLLAMA";

/// The line to log for one answer, if `flag` (the env var's value) is "1".
fn raw_log_line(flag: Option<&str>, body: &Value) -> Option<String> {
    (flag == Some("1")).then(|| format!("ollama response: {}", serde_json::to_string(body).unwrap_or_default()))
}

/// What the AI panel says when a request to Ollama fails: plain words
/// for "not running" and "model missing", Ollama's own otherwise; and the
/// raw error, when there's one, for Copy Details only.
pub(crate) fn describe_error(host: &str, model: &str, e: ureq::Error) -> (String, Option<String>) {
    let line = match e {
        ureq::Error::Transport(t) if t.kind() == ureq::ErrorKind::ConnectionFailed || t.kind() == ureq::ErrorKind::Dns => {
            format!("Ollama isn't running at {host}. Install it from https://ollama.com, or open it, then send your message again.")
        }
        ureq::Error::Transport(t) => {
            return (format!("Couldn't reach Ollama at {host}. Check that it's running, then send your message again."), Some(t.to_string()));
        }
        ureq::Error::Status(code, resp) => {
            let said = resp
                .into_json::<Value>()
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default();
            if code == 404 && said.contains("not found") {
                format!("Ollama doesn't have the model {model}. Run `ollama pull {model}` in a terminal, or choose another model in Settings → AI.")
            } else if said.is_empty() {
                format!("Ollama answered with an error ({code}).")
            } else {
                format!("Ollama said: \u{201C}{said}\u{201D}")
            }
        }
    };
    (line, None)
}

/// An answer that couldn't be read: the line, and `why` for Copy Details.
fn unreadable(why: &str) -> (String, String) {
    ("Ollama's answer couldn't be read, so it stopped here. Send your message again.".into(), why.to_string())
}

/// Run one user turn through Ollama, dispatching any tool calls back into
/// the MCP layer until the model stops asking for tools. Appends every
/// message to `history` so the caller keeps conversation continuity.
/// `host` and `model`: `settings::ollama_target`'s (the environment, the
/// settings, or the defaults).
// Tests fake the turn (`Chat::fake_ollama`): never called there.
#[cfg_attr(test, allow(dead_code))]
pub fn run_turn(
    user_msg: &str,
    host: &str,
    model: &str,
    history: &mut Vec<Value>,
    tx: &async_channel::Sender<OllamaEvent>,
) {
    // The app's calls go to the gate (`mcp::dispatch_pub`): a test checks
    // this line says so.
    run_turn_with(user_msg, host, model, history, tx, &mcp::dispatch_pub)
}

/// `run_turn`, its tool calls sent through `dispatch` (the gate's tests
/// pass the app's `route_call`; the app, `mcp::dispatch_pub`).
pub(crate) fn run_turn_with(
    user_msg: &str,
    host: &str,
    model: &str,
    history: &mut Vec<Value>,
    tx: &async_channel::Sender<OllamaEvent>,
    dispatch: &dyn Fn(&str, &Value) -> Result<String, String>,
) {
    history.push(json!({ "role": "user", "content": user_msg }));
    let tools = ollama_tools();
    let url = format!("{host}/api/chat");

    // Tool-call loop, capped so a model that keeps calling tools can't
    // spin forever.
    for _ in 0..8 {
        // Stopped (`Chat::stop` dropped the turn): no more rounds, no more
        // tool calls.
        if tx.is_closed() {
            return;
        }
        let body = json!({
            "model": model,
            "messages": history,
            "tools": tools,
            "stream": false,
        });

        let resp = ureq::post(&url)
            .timeout(std::time::Duration::from_secs(120))
            .fetch_json(body);
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send_blocking(match describe_error(host, model, e) {
                    (shown, Some(raw)) => OllamaEvent::ErrorWithDetails(shown, raw),
                    (shown, None) => OllamaEvent::Error(shown),
                });
                let _ = tx.send_blocking(OllamaEvent::Done(history.clone()));
                return;
            }
        };
        let body: Value = match resp.into_json() {
            Ok(v) => v,
            Err(e) => {
                let (shown, raw) = unreadable(&e.to_string());
                let _ = tx.send_blocking(OllamaEvent::ErrorWithDetails(shown, raw));
                let _ = tx.send_blocking(OllamaEvent::Done(history.clone()));
                return;
            }
        };
        // The raw answer, with note text in it: only when asked for.
        if let Some(line) = raw_log_line(std::env::var(DEBUG_ENV).ok().as_deref(), &body) {
            eprintln!("{line}");
        }

        let message = body.get("message").cloned().unwrap_or_else(|| json!({}));
        history.push(message.clone());

        // Dispatch tool calls, if any. Hermes 3 normally emits either
        // `tool_calls` as an array or a prose content block; we only treat
        // the structured form as actionable.
        let calls = message
            .get("tool_calls")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if !calls.is_empty() {
            for call in calls {
                if tx.is_closed() {
                    return;
                }
                let name = call["function"]["name"].as_str().unwrap_or("").to_string();
                let args = call["function"]["arguments"].clone();
                let _ = tx.send_blocking(OllamaEvent::ToolCall(name.clone(), args.clone()));
                let result = dispatch(&name, &args).unwrap_or_else(|e| e);
                history.push(json!({
                    "role": "tool",
                    "name": name,
                    "content": result,
                }));
            }
            continue;
        }

        // Plain assistant text → done.
        if let Some(text) = message.get("content").and_then(|v| v.as_str()) {
            if !text.is_empty() {
                let _ = tx.send_blocking(OllamaEvent::AssistantText(text.to_string()));
            }
        }
        let _ = tx.send_blocking(OllamaEvent::Done(std::mem::take(history)));
        return;
    }

    let _ = tx.send_blocking(OllamaEvent::Error(
        "ollama: too many tool-call rounds; stopping".into(),
    ));
    let _ = tx.send_blocking(OllamaEvent::Done(std::mem::take(history)));
}

#[cfg(test)]
mod tests {
    use super::{describe_error, raw_log_line};
    use learning_skills_requests::Fetch as _;

    #[test]
    fn ollamas_answers_are_logged_only_with_the_debug_flag() {
        let body = serde_json::json!({"message": {"content": "my private note text"}});
        assert_eq!(raw_log_line(None, &body), None, "nothing logged by default");
        assert_eq!(raw_log_line(Some("0"), &body), None);
        assert_eq!(raw_log_line(Some(""), &body), None);
        let line = raw_log_line(Some("1"), &body).expect("logged with LSKILLS_DEBUG_OLLAMA=1");
        assert!(line.starts_with("ollama response: ") && line.contains("my private note text"), "{line}");
    }

    #[test]
    fn ollama_not_running_says_so_with_where_to_get_it() {
        // Nothing listens on port 1.
        let e = ureq::post("http://127.0.0.1:1/api/chat").fetch_json(serde_json::json!({})).unwrap_err();
        let (m, _) = describe_error("http://127.0.0.1:1", "llama3.2", e);
        assert!(m.contains("Ollama isn't running at http://127.0.0.1:1"), "{m}");
        assert!(m.contains("https://ollama.com"), "{m}");
        assert!(!m.contains("os error") && !m.contains("Connection Failed"), "{m}");
    }

    /// A connection that breaks: what happened and what to do, in plain
    /// words; the raw error kept for Copy Details, not shown.
    #[test]
    fn a_broken_connection_says_what_to_do_and_keeps_the_raw_error() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((s, _)) = l.accept() {
                drop(s);
            }
        });
        let host = format!("http://127.0.0.1:{port}");
        let e = ureq::post(&format!("{host}/api/chat")).fetch_json(serde_json::json!({})).unwrap_err();
        let (shown, raw) = describe_error(&host, "llama3.2", e);
        assert_eq!(shown, format!("Couldn't reach Ollama at {host}. Check that it's running, then send your message again."));
        let raw = raw.expect("the raw error, for Copy Details");
        assert!(!raw.is_empty() && !shown.contains(&raw), "{raw}");
    }

    /// An answer that isn't JSON: the same, with the parser's words kept
    /// for Copy Details.
    #[test]
    fn an_unreadable_answer_says_what_to_do() {
        let (shown, raw) = super::unreadable("expected value at line 1 column 1");
        assert_eq!(shown, "Ollama's answer couldn't be read, so it stopped here. Send your message again.");
        assert_eq!(raw, "expected value at line 1 column 1");
    }

    #[test]
    fn a_missing_model_says_how_to_get_it() {
        let resp = ureq::Response::new(404, "Not Found", r#"{"error":"model \"llama3.2\" not found, try pulling it first"}"#).unwrap();
        let (m, _) = describe_error("http://localhost:11434", "llama3.2", ureq::Error::Status(404, resp));
        assert!(m.contains("ollama pull llama3.2"), "{m}");
    }

    #[test]
    fn other_errors_keep_ollamas_own_words() {
        let resp = ureq::Response::new(500, "Internal Server Error", r#"{"error":"out of memory"}"#).unwrap();
        let (m, _) = describe_error("http://localhost:11434", "llama3.2", ureq::Error::Status(500, resp));
        assert!(m.contains("out of memory"), "{m}");
    }
}

#[cfg(test)]
#[path = "ollama_gate_tests.rs"]
mod gate_tests;
