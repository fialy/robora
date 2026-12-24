//! Another AI on this Mac (`docs/tasks/local-ai.md`): LM Studio,
//! llama.cpp's server and the like, through the API they share
//! (`/v1/models`, `/v1/chat/completions`). This Mac only, no key.
//!
//! Part 1: the typed address, and the one way to ask it. The address is
//! `http://` to `localhost`, `127.0.0.1` or `[::1]` exactly as typed, any
//! port, and nothing after it but `/v1`. Every request checks it again,
//! goes through an agent that follows no redirect, uses no proxy and
//! resolves names only to this Mac, and reads at most `MAX_ANSWER`.


use learning_skills_requests::Fetch as _;
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

/// The most one answer may be, and one streamed line of it.
pub const MAX_ANSWER: usize = 16 * 1024 * 1024;
pub const MAX_LINE: usize = 1024 * 1024;

/// How long connecting may take (it's this Mac).
const CONNECT_WAIT: Duration = Duration::from_secs(2);

/// What may follow the port.
const PATHS: [&str; 4] = ["", "/", "/v1", "/v1/"];

/// The address as typed, checked: `http://host[:port]`, without `/v1`.
pub fn check_address(typed: &str) -> Result<String, String> {
    let s = typed.trim();
    let Some(rest) = s.strip_prefix("http://") else {
        return Err(if s.starts_with("https://") {
            "Start the address with http://. A program on this Mac doesn\u{2019}t use https.".into()
        } else {
            "Start the address with http://, as in http://localhost:1234.".into()
        });
    };
    if s.contains(['?', '#', '\\']) {
        return Err("The address can\u{2019}t have ?, # or \\ in it.".into());
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return Err("The address can\u{2019}t have a user name in it.".into());
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']').ok_or("The address\u{2019}s [ has no ].")?;
        (format!("[{h}]"), after.strip_prefix(':').map(str::to_string).or_else(|| (!after.is_empty()).then(|| after.to_string())))
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h.to_string(), Some(p.to_string())),
            None => (authority.to_string(), None),
        }
    };
    let host = host.to_ascii_lowercase();
    if !matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
        return Err("Only a program on this Mac: localhost, 127.0.0.1 or [::1].".into());
    }
    if let Some(p) = &port
        && !(p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| (1..=65535).contains(&n)))
    {
        return Err("The port is a number from 1 to 65535.".into());
    }
    if !PATHS.contains(&path) {
        return Err("The address ends at the port, or at /v1.".into());
    }
    let base = match port {
        Some(p) => format!("http://{host}:{p}"),
        None => format!("http://{host}"),
    };
    // What the URL parser makes of it is the same host.
    let parsed = url::Url::parse(&base).map_err(|_| "That isn\u{2019}t an address.".to_string())?;
    if parsed.host_str().map(str::to_ascii_lowercase).as_deref() != Some(host.as_str()) {
        return Err("Only a program on this Mac: localhost, 127.0.0.1 or [::1].".into());
    }
    Ok(base)
}

/// Names resolve only to this Mac, and no DNS is asked.
fn loopback(netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
    let refuse = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "only this Mac");
    let (host, port) = netloc.rsplit_once(':').ok_or_else(refuse)?;
    let port: u16 = port.parse().map_err(|_| refuse())?;
    match host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase().as_str() {
        "localhost" => Ok(vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port)), SocketAddr::from((Ipv6Addr::LOCALHOST, port))]),
        "127.0.0.1" => Ok(vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]),
        "::1" => Ok(vec![SocketAddr::from((Ipv6Addr::LOCALHOST, port))]),
        _ => Err(refuse()),
    }
}

/// The agent every request goes through: no redirects, no proxy, only
/// this Mac. `read`: how long a read may wait (`None`: no limit).
pub(crate) fn agent(read: Option<Duration>) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false).resolver(loopback).timeout_connect(CONNECT_WAIT);
    if let Some(r) = read {
        b = b.timeout_read(r);
    }
    b.build()
}

const CHECK_RUNNING: &str = "Is the program running, with its server on?";

/// What went wrong, in plain words.
fn plain(base: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(401 | 403, _) => "This program asks for a key. Robora can\u{2019}t use one yet.".into(),
        ureq::Error::Status(code, _) => format!("The program at {base} answered with an error ({code})."),
        // What happened, then the one thing to check.
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::ConnectionFailed => format!("Nothing is listening at {base}. {CHECK_RUNNING}"),
            ureq::ErrorKind::Io => format!("No answer from {base}. {CHECK_RUNNING}"),
            _ => format!("Couldn\u{2019}t reach {base}. {CHECK_RUNNING}"),
        },
    }
}

/// `GET {base}/v1{path}`, after checking `base` again.
pub fn get(base: &str, path: &str) -> Result<ureq::Response, String> {
    let base = check_address(base)?;
    let resp = agent(Some(Duration::from_secs(10))).get(&format!("{base}/v1{path}")).fetch().map_err(|e| plain(&base, e))?;
    if (300..400).contains(&resp.status()) {
        return Err(format!("The program at {base} answered with a redirect, which isn\u{2019}t followed."));
    }
    Ok(resp)
}

/// The whole of a short answer, at most `MAX_ANSWER`.
pub fn read_answer(r: impl Read) -> Result<String, String> {
    let mut buf = Vec::new();
    r.take(MAX_ANSWER as u64 + 1).read_to_end(&mut buf).map_err(|_| "The answer broke off.".to_string())?;
    if buf.len() > MAX_ANSWER {
        return Err("The program\u{2019}s answer is too long.".into());
    }
    String::from_utf8(buf).map_err(|_| "The program\u{2019}s answer isn\u{2019}t text.".to_string())
}

/// The models the program has (`/v1/models`).
pub fn models(base: &str) -> Result<Vec<String>, String> {
    let body = read_answer(get(base, "/models")?.into_reader())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "That address didn\u{2019}t answer like an AI program.".to_string())?;
    let data = v["data"].as_array().ok_or("That address didn\u{2019}t answer like an AI program.")?;
    Ok(data.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
}

/// The name when nothing better is known.
pub const ANY_NAME: &str = "AI on this Mac";

/// The program at `base`, where its port is that program's well-known
/// default: LM Studio's 1234, llama.cpp's server's 8080 (and 9931, its
/// newer default). Otherwise not known.
pub fn program_name(base: &str) -> Option<&'static str> {
    let port = check_address(base).ok()?.rsplit_once(':')?.1.parse::<u16>().ok()?;
    match port {
        1234 => Some("LM Studio"),
        8080 | 9931 => Some("llama.cpp"),
        _ => None,
    }
}

/// How a switch, a notice or a line names it: the program, or its address.
pub fn named(base: &str) -> String {
    program_name(base).map(str::to_string).unwrap_or_else(|| check_address(base).unwrap_or_else(|_| ANY_NAME.to_string()))
}

/// The state line's check: whether something answers at `base` with
/// models, and whether `model` is one of them (`helper_check`). On this
/// Mac only, by its address.
pub fn check(base: &str, model: &str) -> crate::helper_check::Helper {
    use crate::helper_check::Helper;
    if base.trim().is_empty() {
        return Helper::LocalNoAddress;
    }
    match models(base) {
        Ok(list) if list.iter().any(|m| m == model) => Helper::Ready,
        Ok(list) if model.is_empty() && list.len() == 1 => Helper::Ready,
        Ok(_) => Helper::LocalNoModel,
        Err(e) if e.starts_with("Nothing is listening") => Helper::LocalNotRunning,
        Err(_) => Helper::Unknown,
    }
}

/// The model a message goes to: the one chosen, or the only one there.
pub fn model_to_use(chosen: &str, list: &[String]) -> Option<String> {
    if !chosen.is_empty() {
        return Some(chosen.to_string());
    }
    (list.len() == 1).then(|| list[0].clone())
}

/// The one streamed request, over a socket of its own (Stop).
#[path = "local_ai_stream.rs"]
pub mod stream;

#[cfg(test)]
#[path = "local_ai_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "local_ai_app_tests.rs"]
mod app_tests;
