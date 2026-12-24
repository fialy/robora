//! Whether the AI panel's helper is there before you type: Claude Code
//! found on disk, or Ollama answering with the chosen model. What the
//! empty panel says about it, and its starter prompts.
//!
//! Checked off the main thread when the panel opens, at launch with it
//! open, when the provider changes, when the window becomes active again,
//! and on "Check again". Claude Code signed in or not comes from `claude
//! auth status` (only its `loggedIn`: the answer also has the person's
//! email and organisation, which are never logged, shown or kept); an
//! answer that can't be read holds nothing back.

use learning_skills_requests::Fetch as _;
use crate::app::Provider;
use std::time::Duration;

/// How long Ollama may take to list its models.
pub const OLLAMA_WAIT: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Helper {
    /// Looking (Claude Code's login shell can take up to 5 s).
    Checking,
    Ready,
    ClaudeMissing,
    /// `claude auth status` says no one is signed in.
    ClaudeSignedOut,
    OllamaNotRunning,
    OllamaNoModel(String),
    /// OpenRouter chosen and no key typed since the app started.
    #[cfg(feature = "openrouter")]
    OpenRouterNoKey,
    /// Another AI on this Mac (`local_ai`): no address typed yet; nothing
    /// listening there; no model chosen, or not the one chosen.
    LocalNoAddress,
    LocalNotRunning,
    LocalNoModel,
    /// No assistant chosen yet (a new library).
    NoChoice,
    /// Ollama elsewhere than this Mac (not asked), or it answered oddly:
    /// nothing to say, sending isn't held back.
    Unknown,
}

impl Helper {
    /// Missing: the send button is dimmed, with this reason.
    pub fn send_blocked(&self) -> Option<String> {
        match self {
            Helper::ClaudeMissing => Some("Claude Code isn't installed".into()),
            Helper::ClaudeSignedOut => Some("Claude Code isn't signed in".into()),
            Helper::OllamaNotRunning => Some("Ollama isn't running".into()),
            Helper::OllamaNoModel(m) => Some(format!("The model {m} isn't downloaded")),
            #[cfg(feature = "openrouter")]
            Helper::OpenRouterNoKey => Some("Add your OpenRouter key first".into()),
            Helper::LocalNoAddress => Some("No address is set for the AI on this Mac".into()),
            Helper::LocalNotRunning => Some("Nothing is listening at the address".into()),
            Helper::LocalNoModel => Some("No model is chosen".into()),
            Helper::NoChoice => Some(CHOOSE_FIRST.into()),
            Helper::Checking | Helper::Ready | Helper::Unknown => None,
        }
    }
}

/// The empty panel's line: "Claude Code · ready". `missing` gets the
/// warning colour; `help` says what to do, with a link or a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateLine {
    pub provider: &'static str,
    pub state: String,
    pub missing: bool,
    pub help: Option<String>,
}

impl StateLine {
    /// What follows the provider's name: "· ready"; nothing when there's
    /// no state to say (just "Ollama", no trailing "·").
    pub fn state_part(&self) -> Option<String> {
        (!self.state.is_empty()).then(|| format!("\u{b7} {}", self.state))
    }

    /// The whole line as drawn: "Claude Code · ready".
    #[cfg(test)]
    pub fn text(&self) -> String {
        match self.state_part() {
            Some(st) => format!("{} {st}", self.provider),
            None => self.provider.to_string(),
        }
    }
}

/// What Send, Live and the panel say while no assistant is chosen.
pub const CHOOSE_FIRST: &str = "Choose an assistant first: in the AI panel, or in Settings \u{2192} AI.";

pub fn provider_name(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "Claude Code",
        Provider::Ollama => "Ollama",
        #[cfg(feature = "openrouter")]
        Provider::OpenRouter => "OpenRouter",
        Provider::Local => crate::local_ai::ANY_NAME,
        Provider::Nobody => "No assistant",
    }
}

pub fn state_line(p: Provider, h: &Helper) -> StateLine {
    let (state, help): (String, Option<String>) = match h {
        Helper::Checking => ("checking\u{2026}".into(), None),
        Helper::Ready => ("ready".into(), None),
        Helper::Unknown => (String::new(), None),
        Helper::ClaudeMissing => (
            "not installed".into(),
            Some("Install Claude Code from https://claude.com/claude-code (it needs a Claude account), or choose Ollama in Settings \u{2192} AI.".into()),
        ),
        Helper::ClaudeSignedOut => ("not signed in".into(), Some(SIGNED_OUT_HELP.into())),
        Helper::OllamaNotRunning => (
            "not running".into(),
            Some("Install Ollama from https://ollama.com, or open it if it's installed. Or choose Claude Code in Settings \u{2192} AI.".into()),
        ),
        #[cfg(feature = "openrouter")]
        Helper::OpenRouterNoKey => (
            "no key".into(),
            Some("Add your OpenRouter key in Settings \u{2192} AI. It's kept only until the app quits.".into()),
        ),
        Helper::OllamaNoModel(m) => (
            format!("model {m} not downloaded"),
            Some(format!("Run `ollama pull {m}` in a terminal, or choose another model in Settings \u{2192} AI.")),
        ),
        Helper::LocalNoAddress => (
            "no address".into(),
            Some("Type the program\u{2019}s address in Settings \u{2192} AI, or choose Look on This Mac there.".into()),
        ),
        Helper::LocalNotRunning => (
            "not running".into(),
            Some("Open the program and start its server, or choose another assistant in Settings \u{2192} AI.".into()),
        ),
        Helper::NoChoice => ("none chosen yet".into(), Some("Choose one below, or in Settings \u{2192} AI.".into())),
        Helper::LocalNoModel => ("no model".into(), Some("Load a model in the program, then choose it in Settings \u{2192} AI.".into())),
    };
    StateLine { provider: provider_name(p), state, missing: h.send_blocked().is_some(), help }
}

/// The AI composer's placeholder, naming what answers: "Ask Claude…",
/// or the Ollama model ("Ask qwen3:8b…").
pub fn composer_placeholder(p: Provider, model: &str) -> String {
    match p {
        Provider::Claude => "Ask Claude\u{2026}".into(),
        Provider::Ollama => format!("Ask {model}\u{2026}"),
        #[cfg(feature = "openrouter")]
        Provider::OpenRouter => format!("Ask {}\u{2026}", model.rsplit('/').next().unwrap_or(model)),
        Provider::Local if model.is_empty() => "Ask the AI on this Mac\u{2026}".into(),
        Provider::Local => format!("Ask {model}\u{2026}"),
        Provider::Nobody => "Choose an assistant first\u{2026}".into(),
    }
}

/// Is `host` this Mac? Only then is Ollama asked before you send.
pub fn is_local(host: &str) -> bool {
    let rest = host.strip_prefix("http://").or_else(|| host.strip_prefix("https://")).unwrap_or(host);
    // The authority ends at the first `/`, `?`, `#` or `\` (as clients
    // read it: `evil.com?@localhost` goes to evil.com).
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    // `user@host`: the host is after the last `@`.
    let authority = authority.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    let name = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

// ---- Claude Code's sign-in (claude-sign-in.md, steps 1 and 2) ----

/// How long `claude auth status` (about 0.1 s) and `--version` may take.
pub const AUTH_WAIT: Duration = Duration::from_secs(2);

/// What to do when Claude Code isn't signed in.
pub const SIGNED_OUT_HELP: &str = "Open Terminal, run `claude`, and sign in. Then come back.";

/// A turn failed on sign-in while `auth status` says signed in: a later
/// Claude Code no longer uses the login here (its `--bare` mode).
pub const SIGN_IN_GONE: &str = "This version of Claude Code no longer uses your sign-in here. Choose Ollama in Settings \u{2192} AI for now.";

/// The last `auth status` read, and the version: this app's run only.
static SIGNED_IN: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
static VERSION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// `loggedIn` from `claude auth status`'s JSON; anything else unknown.
pub fn logged_in(stdout: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(stdout.trim()).ok()?.get("loggedIn")?.as_bool()
}

/// `claude` with `args`: its output, if it ends well within `wait`. The
/// output is only returned, never logged.
fn run_quietly(claude: &std::path::Path, args: &[&str], wait: Duration) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(claude).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let until = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return st.success().then_some(out);
            }
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Signed in to Claude Code, by `claude auth status`; `None` when it
/// can't be told (an older version, a time-out, odd output).
pub fn auth_status(claude: &std::path::Path, wait: Duration) -> Option<bool> {
    logged_in(&run_quietly(claude, &["auth", "status"], wait)?)
}

/// `claude --version`'s first line, in plain characters, at most 60.
pub fn claude_version(claude: &std::path::Path) -> Option<String> {
    let out = run_quietly(claude, &["--version"], AUTH_WAIT)?;
    let line: String = out.lines().next()?.chars().filter(|c| c.is_ascii_alphanumeric() || " .()-+_".contains(*c)).collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then(|| line.chars().take(60).collect())
}

/// Claude Code's state from where it is (`None`: not found). With `ask`
/// it's asked whether someone is signed in, and its version is noted.
pub fn claude_state(claude: Option<std::path::PathBuf>, ask: bool) -> Helper {
    let Some(claude) = claude else { return Helper::ClaudeMissing };
    if !ask {
        return Helper::Ready;
    }
    let signed = auth_status(&claude, AUTH_WAIT);
    if let Ok(mut s) = SIGNED_IN.lock() {
        *s = signed;
    }
    if let (Some(v), Ok(mut slot)) = (claude_version(&claude), VERSION.lock()) {
        *slot = Some(v);
    }
    if signed == Some(false) { Helper::ClaudeSignedOut } else { Helper::Ready }
}

/// The version noted by the last check.
pub fn noted_version() -> Option<String> {
    VERSION.lock().ok().and_then(|v| v.clone())
}

/// What the last `auth status` said.
pub fn last_signed_in() -> Option<bool> {
    SIGNED_IN.lock().ok().and_then(|s| *s)
}

/// Copy Details for a Claude turn's error: the versions, and Claude
/// Code's own if it's known.
pub fn claude_details(what: &str, error: &str) -> String {
    let mut d = crate::feedback::details(what, error);
    if let Some(v) = noted_version() {
        d.push_str(&format!("Claude Code {v}\n"));
    }
    d
}

/// A turn's error says it failed on sign-in.
pub fn sign_in_failure(error: &str) -> bool {
    let e = error.to_lowercase();
    ["please run /login", "not logged in", "invalid api key", "oauth token has expired", "authentication_error"].iter().any(|w| e.contains(w))
}

/// The plain words for a sign-in failure, by what `auth status` last said.
pub fn sign_in_words(signed_in: Option<bool>) -> String {
    match signed_in {
        Some(true) => SIGN_IN_GONE.to_string(),
        _ => format!("Claude Code isn\u{2019}t signed in. {SIGNED_OUT_HELP}"),
    }
}

#[cfg(test)]
thread_local! {
    /// The fake `claude` a test checks with; without one, tests never
    /// start a `claude` (`claude_state` with `ask` off).
    static FAKE: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_fake_claude(p: Option<std::path::PathBuf>) {
    FAKE.with(|f| *f.borrow_mut() = p);
}

/// Where the check finds Claude Code, and whether it may ask it: a test's
/// fake, or (outside tests) the real one.
pub fn claude_to_check() -> (Option<std::path::PathBuf>, bool) {
    #[cfg(test)]
    if let Some(p) = FAKE.with(|f| f.borrow().clone()) {
        return (Some(p), true);
    }
    (None, !cfg!(test))
}

/// Does Ollama's model list have `model`? "llama3.2" is "llama3.2:latest".
pub fn has_model(names: &[String], model: &str) -> bool {
    let full = |m: &str| if m.contains(':') { m.to_string() } else { format!("{m}:latest") };
    let want = full(model.trim());
    names.iter().any(|n| full(n) == want)
}

/// The names in a `GET /api/tags` answer.
pub fn tag_names(body: &serde_json::Value) -> Option<Vec<String>> {
    let models = body.get("models")?.as_array()?;
    Some(models.iter().filter_map(|m| m.get("name").or_else(|| m.get("model")).and_then(|n| n.as_str()).map(str::to_string)).collect())
}

/// Ollama's state from one `GET /api/tags`. Blocking (at most
/// `OLLAMA_WAIT`): call it off the main thread. Hosts other than this
/// Mac aren't asked.
pub fn check_ollama(host: &str, model: &str) -> Helper {
    if !is_local(host) {
        return Helper::Unknown;
    }
    let agent = ureq::AgentBuilder::new().timeout(OLLAMA_WAIT).build();
    match agent.get(&format!("{}/api/tags", host.trim_end_matches('/'))).fetch() {
        Ok(resp) => match resp.into_json::<serde_json::Value>().ok().as_ref().and_then(tag_names) {
            Some(names) if has_model(&names, model) => Helper::Ready,
            Some(_) => Helper::OllamaNoModel(model.to_string()),
            None => Helper::Unknown,
        },
        Err(ureq::Error::Transport(t)) if matches!(t.kind(), ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Dns) => {
            Helper::OllamaNotRunning
        }
        Err(_) => Helper::Unknown,
    }
}

/// A starter prompt: its label and the text it puts in the composer (the
/// caret goes at its end). Nothing is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub label: &'static str,
    pub fill: &'static str,
}

/// With a note open, four (they ask you to think, not to be written
/// for: "your own words"); with none, only "Find notes about".
pub fn chips(note_open: bool) -> Vec<Chip> {
    let find = Chip { label: "Find notes about\u{2026}", fill: "Find notes about " };
    if note_open {
        vec![
            Chip { label: "Quiz me on this note", fill: "Quiz me on this note" },
            Chip { label: "Check my explanation", fill: "Check my explanation" },
            Chip { label: "Break this skill into pieces", fill: "Break this skill into pieces" },
            find,
        ]
    } else {
        vec![find]
    }
}

/// What the panel says for `now`: the last result if it was for that
/// provider, else "checking…" (never the other helper's state).
pub fn shown(known: &(Provider, Helper), now: Provider) -> Helper {
    // None chosen: nothing to check, known at once.
    if now == Provider::Nobody {
        return Helper::NoChoice;
    }
    if known.0 == now { known.1.clone() } else { Helper::Checking }
}

/// While a check runs: the same provider keeps what it had (no flicker to
/// "checking…" on each return to the window); another one starts at
/// "checking…".
pub fn while_checking(known: &(Provider, Helper), now: Provider) -> (Provider, Helper) {
    (now, shown(known, now))
}

/// The chips to draw: none once anything is typed, so a click never
/// replaces a half-written message.
pub fn visible_chips(note_open: bool, composer: &str) -> Vec<Chip> {
    if composer.trim().is_empty() { chips(note_open) } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(p: Provider, h: Helper) -> (String, bool) {
        let l = state_line(p, &h);
        (l.text(), l.missing)
    }

    #[test]
    fn the_state_line_for_each_case() {
        assert_eq!(line(Provider::Claude, Helper::Ready), ("Claude Code \u{b7} ready".into(), false));
        assert_eq!(line(Provider::Claude, Helper::Checking), ("Claude Code \u{b7} checking\u{2026}".into(), false));
        assert_eq!(line(Provider::Claude, Helper::ClaudeMissing), ("Claude Code \u{b7} not installed".into(), true));
        assert_eq!(line(Provider::Ollama, Helper::Ready), ("Ollama \u{b7} ready".into(), false));
        assert_eq!(line(Provider::Ollama, Helper::OllamaNotRunning), ("Ollama \u{b7} not running".into(), true));
        assert_eq!(
            line(Provider::Ollama, Helper::OllamaNoModel("qwen3:8b".into())),
            ("Ollama \u{b7} model qwen3:8b not downloaded".into(), true)
        );
        assert_eq!(line(Provider::Ollama, Helper::Unknown), ("Ollama".into(), false), "no trailing \u{b7}");
        let help = |p, h| state_line(p, &h).help.unwrap_or_default();
        assert!(help(Provider::Claude, Helper::ClaudeMissing).contains("https://claude.com/claude-code"));
        assert!(help(Provider::Ollama, Helper::OllamaNotRunning).contains("https://ollama.com"));
        assert!(help(Provider::Ollama, Helper::OllamaNoModel("qwen3:8b".into())).contains("`ollama pull qwen3:8b`"));
        assert_eq!(state_line(Provider::Claude, &Helper::Ready).help, None);
    }

    #[test]
    fn the_composer_names_the_helper_that_answers() {
        assert_eq!(composer_placeholder(Provider::Claude, "qwen3:8b"), "Ask Claude\u{2026}");
        assert_eq!(composer_placeholder(Provider::Ollama, "qwen3:8b"), "Ask qwen3:8b\u{2026}");
    }

    #[test]
    fn only_a_missing_helper_holds_back_sending() {
        assert_eq!(Helper::ClaudeMissing.send_blocked().as_deref(), Some("Claude Code isn't installed"));
        assert_eq!(Helper::OllamaNotRunning.send_blocked().as_deref(), Some("Ollama isn't running"));
        assert_eq!(Helper::OllamaNoModel("m".into()).send_blocked().as_deref(), Some("The model m isn't downloaded"));
        for h in [Helper::Ready, Helper::Checking, Helper::Unknown] {
            assert_eq!(h.send_blocked(), None, "{h:?}");
        }
    }

    #[test]
    fn ollamas_model_list_says_which_models_are_there() {
        let body = json!({"models": [{"name": "qwen3:8b", "model": "qwen3:8b"}, {"name": "llama3.2:latest"}]});
        let names = tag_names(&body).unwrap();
        assert!(has_model(&names, "qwen3:8b"));
        assert!(has_model(&names, "llama3.2"), "no tag is :latest");
        assert!(!has_model(&names, "qwen3:14b"));
        assert!(!has_model(&names, "qwen3"), "qwen3 is qwen3:latest, not qwen3:8b");
        assert_eq!(tag_names(&json!({"error": "x"})), None);
        assert_eq!(tag_names(&json!({"models": []})), Some(vec![]));
    }

    #[test]
    fn only_this_mac_is_asked() {
        for h in ["http://127.0.0.1:11434", "http://localhost:11434", "http://[::1]:11434", "http://localhost"] {
            assert!(is_local(h), "{h}");
        }
        for h in ["http://10.0.0.2:11434", "https://ollama.example.com", "http://localhost.evil.com:11434"] {
            assert!(!is_local(h), "{h}");
        }
        assert_eq!(check_ollama("http://10.0.0.2:11434", "qwen3:8b"), Helper::Unknown);
    }

    #[test]
    fn nothing_listening_is_not_running() {
        // A port below 1024, which `bind(":0")` never hands out: a freed
        // ephemeral port was sometimes taken by another test's listener
        // between its release and this check, so the check got an answer.
        // Port 9 (discard) has nothing on it here; said plainly if it has.
        let port = 9;
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err(), "something listens on 127.0.0.1:{port} on this machine");
        assert_eq!(check_ollama(&format!("http://127.0.0.1:{port}"), "qwen3:8b"), Helper::OllamaNotRunning);
    }

    #[test]
    fn an_answer_tells_ready_from_model_missing() {
        use std::io::{Read, Write};
        let serve = |body: &'static str| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
            format!("http://127.0.0.1:{port}")
        };
        let tags = r#"{"models":[{"name":"qwen3:8b"}]}"#;
        assert_eq!(check_ollama(&serve(tags), "qwen3:8b"), Helper::Ready);
        assert_eq!(check_ollama(&serve(tags), "llama3.2"), Helper::OllamaNoModel("llama3.2".into()));
    }

    #[test]
    fn the_chips_follow_whether_a_note_is_open() {
        let labels = |open| chips(open).into_iter().map(|c| c.label).collect::<Vec<_>>();
        assert_eq!(labels(true), ["Quiz me on this note", "Check my explanation", "Break this skill into pieces", "Find notes about\u{2026}"]);
        assert_eq!(labels(false), ["Find notes about\u{2026}"]);
        assert_eq!(chips(false)[0].fill, "Find notes about ", "the caret goes after \u{201C}about \u{201D}");
    }

    #[test]
    fn after_a_switch_the_other_helpers_state_is_never_shown() {
        let known = (Provider::Claude, Helper::ClaudeMissing);
        // Switched to Ollama, its check not back yet.
        let now = while_checking(&known, Provider::Ollama);
        assert_eq!(state_line(Provider::Ollama, &shown(&now, Provider::Ollama)).text(), "Ollama \u{b7} checking\u{2026}");
        assert_eq!(shown(&known, Provider::Ollama).send_blocked(), None, "send isn't dimmed for Claude's reason");
        // Checking Claude again (back to the window): it stays as it was.
        assert_eq!(while_checking(&known, Provider::Claude), known);
        assert_eq!(shown(&known, Provider::Claude), Helper::ClaudeMissing);
    }

    #[test]
    fn the_chips_go_once_anything_is_typed() {
        assert_eq!(visible_chips(true, "").len(), 4);
        assert_eq!(visible_chips(true, "  \n").len(), 4, "only spaces: still empty");
        assert!(visible_chips(true, "what did I").is_empty());
        assert!(visible_chips(false, "x").is_empty());
    }
}

#[cfg(test)]
#[path = "claude_sign_in_tests.rs"]
mod sign_in_tests;
