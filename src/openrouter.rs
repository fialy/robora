//! OpenRouter, in the owner's own build only (the `openrouter` feature;
//! `scripts/release.sh` refuses it). The turn is Ollama's (`ollama.rs`):
//! one POST per round, the tool calls run here through the app
//! (`mcp::dispatch_pub`, which refuses locked notes), at most 8 rounds,
//! no streaming.
//!
//! The key is typed by the owner into Settings › AI and kept in this
//! process's memory only (`KEY`): never in a file, the settings, the
//! Keychain, a log, an error text or a child's environment. It's asked
//! for again after each start.
//!
//! Every request goes to `https://openrouter.ai` only, follows no
//! redirect, uses no proxy from the environment, and has 120 s.

use learning_skills_requests::Fetch as _;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

/// The one host requests go to.
pub const HOST: &str = "openrouter.ai";
const BASE: &str = "https://openrouter.ai/api/v1";

/// The model first in the list (and chosen until another is).
pub const DEFAULT_MODEL: &str = "deepseek/deepseek-v4.1-flash-1214";

/// The short list offered in Settings › AI; any other id can be typed.
pub const MODELS: &[&str] = &[DEFAULT_MODEL];

/// The most tokens one step may write (`max_tokens`), its thinking
/// included; the price limit and the model's own limit may make it less
/// (`step_tokens`).
pub const MAX_TOKENS: u32 = 65_536;

/// The tools that write to a note.
const WRITES: &[&str] = &["create_note", "write_note", "append_to_note", "insert_after_block", "replace_block", "add_svg", "add_page"];

/// Steps that read, in one turn (against a model that reads in a loop):
/// the last of them may not call tools, it answers with what was read.
/// Steps that only write don't count, so a long note written in parts
/// finishes; the price limit is what holds a turn's cost.
const READS: usize = 8;
/// Every step in one turn, whatever it does: a backstop.
const TOTAL: usize = 30;

/// Stop's tooltip, with OpenRouter chosen.
pub fn stop_tip(cx: &gpui::App) -> String {
    match crate::shortcuts::key_of(&crate::app::StopAi, cx) {
        Some(key) => format!("Stop ({key}). What was already sent may still be charged."),
        None => "Stop. What was already sent may still be charged.".to_string(),
    }
}

/// The price limit's small text in Settings › AI.
pub const LIMIT_ABOUT: &str = "Checked after each step of an answer: the answer stops before the next step once it's reached. One step can go over by its own cost.";

// ---- the key ----

/// The owner's key. Its `Debug` never shows it.
#[derive(Clone)]
pub struct Key(String);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(…)")
    }
}

static KEY: Mutex<Option<Key>> = Mutex::new(None);

/// Keep `typed` as the key, in memory only. Spaces around it are dropped;
/// a key is plain printable ASCII.
pub fn set_key(typed: &str) -> Result<(), &'static str> {
    let k = typed.trim();
    if k.is_empty() {
        return Err("Paste your OpenRouter key first.");
    }
    if k.len() > 400 || !k.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("That doesn't look like an OpenRouter key.");
    }
    *KEY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Key(k.to_string()));
    Ok(())
}

/// Forget the key at once (Remove).
pub fn forget_key() {
    *KEY.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn key() -> Option<Key> {
    KEY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Where a key is checked: OpenRouter's endpoint for the key in use,
/// `GET /api/v1/key` (https://openrouter.ai/docs/api/reference/limits, read
/// 2026-12-24). It asks no model, so no tokens are spent. Read on the
/// thread asking, as tests point it elsewhere.
pub fn key_check_url() -> String {
    format!("{}/key", base())
}

/// Whether OpenRouter takes `key`: one GET to `url`, never a paid call.
/// What it says never holds the key, and nothing is kept or logged.
pub fn check_key(url: &str, key: &Key) -> Result<(), String> {
    if !allowed(url) {
        return Err("Not OpenRouter's address; nothing was sent.".into());
    }
    match agent().get(url).set("Authorization", &format!("Bearer {}", key.0)).fetch() {
        Ok(r) if (200..300).contains(&r.status()) => Ok(()),
        Ok(r) => Err(format!("OpenRouter answered {}; nothing was checked.", r.status())),
        Err(ureq::Error::Status(401 | 403, _)) => Err("OpenRouter didn\u{2019}t take this key. Check it, or make a new one on openrouter.ai.".into()),
        Err(ureq::Error::Status(code, _)) => Err(format!("OpenRouter answered {code}. Try Check again in a moment.")),
        Err(e) => Err(scrub(&network_words(&e), key)),
    }
}

/// `s` with `key` cut out, should it ever be in it.
fn scrub(s: &str, key: &Key) -> String {
    if key.0.is_empty() { s.to_string() } else { s.replace(&key.0, "…") }
}

// ---- where requests go ----

/// The API's address. Tests point it at a server on this Mac; nothing
/// else can (`test_base` is test code only).
fn base() -> String {
    #[cfg(test)]
    if let Some(b) = test_base::get() {
        return b;
    }
    BASE.to_string()
}

#[cfg(test)]
pub(crate) mod test_base {
    use std::cell::RefCell;
    thread_local! {
        static TEST_BASE: RefCell<Option<String>> = const { RefCell::new(None) };
    }
    pub fn set(b: Option<String>) {
        TEST_BASE.with(|t| *t.borrow_mut() = b);
    }
    pub fn get() -> Option<String> {
        TEST_BASE.with(|t| t.borrow().clone())
    }
}

/// Whether `url` may be asked: https to `openrouter.ai` (in tests, also
/// http to 127.0.0.1).
fn allowed(url: &str) -> bool {
    let ours = url.strip_prefix("https://").is_some_and(|r| r.split('/').next() == Some(HOST));
    #[cfg(test)]
    let ours = ours || url.starts_with("http://127.0.0.1:");
    ours
}

/// No redirect, no proxy from the environment, 120 s; https only outside
/// tests.
fn agent() -> ureq::Agent {
    let b = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false).timeout(Duration::from_secs(120));
    #[cfg(not(test))]
    let b = b.https_only(true);
    b.build()
}

/// The longest a step may go without a byte, and the longest one step
/// may take. OpenRouter answers 200 at once and keeps the connection open
/// (with whitespace) while the host writes, so a step with a lot of room
/// and thinking can take minutes: one wait for the whole request cut such
/// a step's answer off (633: "couldn't be read").
const STEP_QUIET: Duration = Duration::from_secs(300);
const STEP_MOST: Duration = Duration::from_secs(20 * 60);

fn step_waits() -> (Duration, Duration) {
    #[cfg(test)]
    if let Some(w) = test_waits::get() {
        return w;
    }
    (STEP_QUIET, STEP_MOST)
}

#[cfg(test)]
pub(crate) mod test_waits {
    use std::cell::Cell;
    use std::time::Duration;
    thread_local! {
        static WAITS: Cell<Option<(Duration, Duration)>> = const { Cell::new(None) };
    }
    pub fn set(w: Option<(Duration, Duration)>) {
        WAITS.with(|t| t.set(w));
    }
    pub fn get() -> Option<(Duration, Duration)> {
        WAITS.with(|t| t.get())
    }
}

/// The agent for a turn's steps: no byte for `step_waits().0` ends a
/// step (ureq's overall timeout would override that one, so the most a
/// step may take is kept by `read_step`).
fn step_agent() -> ureq::Agent {
    let (quiet, _) = step_waits();
    let b = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false).timeout_connect(Duration::from_secs(30)).timeout_read(quiet).timeout_write(quiet);
    #[cfg(not(test))]
    let b = b.https_only(true);
    b.build()
}

/// A step's answer, read whole: what went wrong in plain words (its
/// size, never its text, which may hold a note's), else its JSON.
/// `stopped` (Stop pressed) is looked at after each piece that comes:
/// then the connection is dropped at once (an empty error), so OpenRouter
/// can stop writing, and charging.
fn read_step(r: ureq::Response, started: std::time::Instant, stopped: &dyn Fn() -> bool, tx: &async_channel::Sender<Event>) -> Result<(Value, bool), String> {
    if r.content_type() == "text/event-stream" {
        return read_stream(r, started, stopped, tx).map(|v| (v, true));
    }
    read_whole(r, started, stopped).map(|v| (v, false))
}

/// A whole answer (not streamed: an error, or a host that doesn't
/// stream), as `read_step`.
fn read_whole(r: ureq::Response, started: std::time::Instant, stopped: &dyn Fn() -> bool) -> Result<Value, String> {
    let (_, most) = step_waits();
    let status = r.status();
    let mut body = Vec::new();
    use std::io::Read as _;
    let mut reader = r.into_reader().take(32 << 20);
    let mut chunk = [0u8; 16 << 10];
    let failed = loop {
        if stopped() {
            return Err(String::new());
        }
        if started.elapsed() > most {
            return Err(too_long(most));
        }
        match reader.read(&mut chunk) {
            Ok(0) => break None,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => break Some(e),
        }
    };
    if let Some(e) = failed {
        return Err(read_failed(&e, started, body.len()));
    }
    serde_json::from_slice(&body).map_err(|e| {
        if e.is_eof() {
            cut_off(body.len())
        } else {
            format!("OpenRouter's answer wasn't JSON (HTTP {status}, {} bytes). Ask again.", body.len())
        }
    })
}

/// What went wrong reading a step, in words: its size, never its text.
fn read_failed(e: &std::io::Error, started: std::time::Instant, bytes: usize) -> String {
    let (quiet, most) = step_waits();
    let timed_out = matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock);
    if timed_out && started.elapsed() > most {
        too_long(most)
    } else if timed_out {
        format!("OpenRouter sent nothing for {} in the middle of an answer, so the app stopped waiting. Ask again.", minutes(quiet))
    } else {
        cut_off(bytes)
    }
}

fn too_long(most: Duration) -> String {
    format!("One step took longer than {}, so the app stopped waiting. Ask for less at once, or choose a lower Thinking level in Settings \u{2192} AI.", minutes(most))
}

fn cut_off(bytes: usize) -> String {
    format!("OpenRouter's answer was cut off after {bytes} bytes. Ask again.")
}

/// The longest line of a stream, and the longest a tool call's
/// arguments may get (as `local_ai_stream`'s).
const LINE_MOST: usize = 2 << 20;
const ARGS_MOST: usize = 1 << 20;
/// The most tool calls in one step (as `local_ai_stream::MAX_CALLS`).
const CALLS_MOST: usize = 16;

/// A streamed step (`"stream": true`): its text sent as `Event::Text`
/// pieces as they come; the rest put together into the shape of a whole
/// answer, so the turn treats both alike. Stop is looked at after each
/// piece read and each line; then the connection is dropped (an empty
/// error). Errors say what went wrong, never the answer's text.
fn read_stream(r: ureq::Response, started: std::time::Instant, stopped: &dyn Fn() -> bool, tx: &async_channel::Sender<Event>) -> Result<Value, String> {
    let (_, most) = step_waits();
    use std::io::Read as _;
    let mut reader = r.into_reader().take(32 << 20);
    let mut chunk = [0u8; 16 << 10];
    let mut pending: Vec<u8> = Vec::new();
    let mut read = 0;
    let mut s = Stream::default();
    let one = |line: &[u8], s: &mut Stream| -> Result<(), String> {
        let line = std::str::from_utf8(line).map_err(|_| "OpenRouter's answer couldn\u{2019}t be read (not text). Ask again.".to_string())?;
        if let Some(t) = s.line(line.trim_end_matches('\r'))? {
            let _ = tx.send_blocking(Event::Text(t));
        }
        Ok(())
    };
    loop {
        if stopped() {
            return Err(String::new());
        }
        if started.elapsed() > most {
            return Err(too_long(most));
        }
        let n = match reader.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(read_failed(&e, started, read)),
        };
        read += n;
        if n == 0 {
            if !pending.is_empty() {
                let rest = std::mem::take(&mut pending);
                one(&rest, &mut s)?;
            }
            break;
        }
        pending.extend_from_slice(&chunk[..n]);
        while let Some(at) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=at).collect();
            one(&line[..line.len() - 1], &mut s)?;
            if stopped() {
                return Err(String::new());
            }
            if s.ended() {
                return s.answer();
            }
        }
        if pending.len() > LINE_MOST {
            return Err(format!("A line of OpenRouter's answer was longer than {} MB, so the answer stopped. Ask again.", LINE_MOST >> 20));
        }
    }
    if !s.ended() {
        return Err(cut_off(read));
    }
    s.answer()
}

/// One tool call as it came in pieces.
#[derive(Default)]
struct Partial {
    index: u64,
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

/// A step's stream put together: the rules for its tool calls are
/// `local_ai_stream::Assembler`'s (reviewed), in OpenRouter's words.
#[derive(Default)]
struct Stream {
    text: String,
    reasoning: String,
    details: Vec<Value>,
    calls: Vec<Partial>,
    finish: Option<String>,
    usage: Value,
    error: Option<Value>,
    done: bool,
}

impl Stream {
    /// Over: `[DONE]` or an error came. A finish alone isn't the end:
    /// the usage chunk comes after it, just before `[DONE]`.
    fn ended(&self) -> bool {
        self.done || self.error.is_some()
    }

    /// One line: `Ok(Some(text))` for new text to show.
    fn line(&mut self, line: &str) -> Result<Option<String>, String> {
        // Comments (": OPENROUTER PROCESSING") and other fields: skipped.
        let Some(data) = line.strip_prefix("data:") else { return Ok(None) };
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        if data.is_empty() {
            return Ok(None);
        }
        let v: Value = serde_json::from_str(data).map_err(|_| "OpenRouter\u{2019}s answer couldn\u{2019}t be read (a line wasn\u{2019}t JSON). Ask again.".to_string())?;
        if v["usage"].is_object() {
            self.usage = v["usage"].clone();
        }
        let choice = &v["choices"][0];
        if let Some(e) = v["error"].as_object().or_else(|| choice["error"].as_object()) {
            self.error = Some(Value::Object(e.clone()));
            return Ok(None);
        }
        if let Some(r) = choice["finish_reason"].as_str().filter(|r| !r.is_empty()) {
            self.finish = Some(r.to_string());
        }
        let delta = &choice["delta"];
        if let Some(r) = delta["reasoning"].as_str() {
            self.reasoning.push_str(r);
        }
        if let Some(d) = delta["reasoning_details"].as_array() {
            for piece in d {
                self.detail(piece);
            }
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for piece in calls {
                self.call(piece)?;
            }
        }
        match delta["content"].as_str().filter(|t| !t.is_empty()) {
            Some(t) => {
                self.text.push_str(t);
                Ok(Some(t.to_string()))
            }
            None => Ok(None),
        }
    }

    /// A piece of the reasoning's details: joined to the last one of the
    /// same index and type, else a new one.
    fn detail(&mut self, piece: &Value) {
        let same = |d: &Value| d["index"] == piece["index"] && d["type"] == piece["type"];
        match self.details.last_mut().filter(|d| same(d)) {
            Some(d) => {
                for (k, v) in piece.as_object().into_iter().flatten() {
                    match (k.as_str(), v.as_str(), d[k].as_str()) {
                        ("text" | "summary" | "data", Some(more), Some(had)) => d[k] = json!(format!("{had}{more}")),
                        _ => d[k] = v.clone(),
                    }
                }
            }
            None => self.details.push(piece.clone()),
        }
    }

    fn call(&mut self, piece: &Value) -> Result<(), String> {
        let Some(index) = piece["index"].as_u64() else {
            return Err("OpenRouter sent a tool call without its number, so the answer stopped. Ask again.".into());
        };
        let at = match self.calls.iter().position(|c| c.index == index) {
            Some(at) => at,
            None => {
                if self.calls.len() >= CALLS_MOST {
                    return Err(format!("The model asked for too many tools at once (more than {CALLS_MOST}), so the answer stopped. Ask again, perhaps about less at once."));
                }
                self.calls.push(Partial { index, ..Partial::default() });
                self.calls.len() - 1
            }
        };
        let p = &mut self.calls[at];
        let twice = || "OpenRouter sent two tool calls with one number, so the answer stopped. Ask again.".to_string();
        if let Some(id) = piece["id"].as_str().filter(|s| !s.is_empty()) {
            match &p.id {
                Some(had) if had != id => return Err(twice()),
                _ => p.id = Some(id.to_string()),
            }
        }
        if let Some(name) = piece["function"]["name"].as_str().filter(|s| !s.is_empty()) {
            match &p.name {
                Some(had) if had != name => return Err(twice()),
                _ => p.name = Some(name.to_string()),
            }
        }
        if let Some(a) = piece["function"]["arguments"].as_str() {
            p.arguments.push_str(a);
            if p.arguments.len() > ARGS_MOST {
                return Err(format!("A tool call from the model was too long (over {} MB), so the answer stopped. Ask for it in parts.", ARGS_MOST >> 20));
            }
        }
        Ok(())
    }

    /// The step as a whole answer's JSON. A call without its id or name
    /// ends the turn; nothing of it is run.
    fn answer(self) -> Result<Value, String> {
        if let Some(e) = self.error {
            return Ok(json!({ "error": e, "usage": self.usage }));
        }
        let mut calls = Vec::new();
        for p in self.calls {
            let (Some(id), Some(name)) = (p.id, p.name) else {
                return Err("OpenRouter sent a tool call without its name or id, so the answer stopped. Ask again.".into());
            };
            let arguments = if p.arguments.trim().is_empty() { "{}".to_string() } else { p.arguments };
            calls.push(json!({ "id": id, "type": "function", "function": { "name": name, "arguments": arguments } }));
        }
        let mut message = json!({ "role": "assistant", "content": if self.text.is_empty() { Value::Null } else { json!(self.text) } });
        if !calls.is_empty() {
            message["tool_calls"] = json!(calls);
        }
        if !self.reasoning.is_empty() {
            message["reasoning"] = json!(self.reasoning);
        }
        if !self.details.is_empty() {
            message["reasoning_details"] = json!(self.details);
        }
        Ok(json!({ "choices": [{ "message": message, "finish_reason": self.finish }], "usage": self.usage }))
    }
}

/// A wait in words: "5 minutes", "20 minutes", "0.2 seconds".
fn minutes(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s >= 60. {
        let m = (s / 60.).round() as u64;
        format!("{m} minute{}", if m == 1 { "" } else { "s" })
    } else {
        format!("{} seconds", (s * 10.).round() / 10.)
    }
}

// ---- the public models list (no key) ----

/// A model as the public list has it: prices in dollars per token.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub prompt: f64,
    pub completion: f64,
    pub tools: bool,
    /// The most it writes in one step (`top_provider.max_completion_tokens`).
    pub max_out: Option<u32>,
    /// Whether it thinks, and takes a thinking level.
    pub thinks: bool,
}

impl Model {
    /// Its name without the maker: "DeepSeek V4.1 Flash 1214".
    pub fn short_name(&self) -> String {
        self.name.split_once(": ").map_or(self.name.as_str(), |(_, n)| n).to_string()
    }
}

/// The models in OpenRouter's public list
/// (https://openrouter.ai/docs/api-reference/list-available-models):
/// `pricing.prompt` and `pricing.completion` are dollars per token, as
/// strings; `supported_parameters` lists "tools" for a model that can
/// use them. Asked without the key.
pub fn models() -> Result<Vec<Model>, String> {
    let url = format!("{}/models", base());
    if !allowed(&url) {
        return Err("not OpenRouter's address".into());
    }
    let r = agent().get(&url).fetch().map_err(|e| network_words(&e))?;
    if !(200..300).contains(&r.status()) {
        return Err(format!("OpenRouter's model list answered {}.", r.status()));
    }
    let v: Value = r.into_json().map_err(|_| "OpenRouter's model list couldn't be read.".to_string())?;
    Ok(parse_models(&v))
}

fn parse_models(v: &Value) -> Vec<Model> {
    let price = |m: &Value, k: &str| m["pricing"][k].as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| m["pricing"][k].as_f64());
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(Model {
                id: m["id"].as_str()?.to_string(),
                name: m["name"].as_str().unwrap_or_else(|| m["id"].as_str().unwrap_or("")).to_string(),
                prompt: price(m, "prompt")?,
                completion: price(m, "completion")?,
                tools: m["supported_parameters"].as_array().is_some_and(|p| p.iter().any(|x| x == "tools")),
                thinks: m["supported_parameters"].as_array().is_some_and(|p| p.iter().any(|x| x == "reasoning" || x == "reasoning_effort")),
                max_out: m["top_provider"]["max_completion_tokens"].as_u64().map(|n| n.min(u32::MAX as u64) as u32).filter(|n| *n > 0),
            })
        })
        .collect()
}

/// The public list, read once a run (`model_info`).
static LIST: Mutex<Vec<Model>> = Mutex::new(Vec::new());

/// `id` in the public list, read from OpenRouter if it isn't yet (never
/// on the main thread: it may wait for the network).
// The chat fakes its turns in tests: not called there.
#[cfg_attr(test, allow(dead_code))]
pub fn model_info(id: &str) -> Option<Model> {
    let find = |l: &[Model]| l.iter().find(|m| m.id == id).cloned();
    if let Some(m) = find(&LIST.lock().unwrap_or_else(|e| e.into_inner())) {
        return Some(m);
    }
    let got = models().ok()?;
    let m = find(&got);
    *LIST.lock().unwrap_or_else(|e| e.into_inner()) = got;
    m
}

/// `id` in the list as already read, never asking OpenRouter: for the
/// main thread (Settings).
pub fn known_model(id: &str) -> Option<Model> {
    LIST.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|m| m.id == id).cloned()
}

/// The thinking levels offered: what's saved, its words, its id.
pub const THINKING: &[(&str, &str, &str)] = &[("", "Model's own", "openrouter-thinking-own"), ("high", "High", "openrouter-thinking-high"), ("low", "Low", "openrouter-thinking-low"), ("none", "Off", "openrouter-thinking-off")];

/// "Cheapest host"'s small text.
pub const CHEAPEST_ABOUT: &str = "Some of the cheapest hosts run a reduced version of the model, which can answer less well.";

/// The `Ask` for `id`, its prices and name from the public list.
// The chat fakes its turns in tests: not called there.
#[cfg_attr(test, allow(dead_code))]
pub fn ask_for(id: &str, limit: f64) -> Ask {
    let info = model_info(id);
    Ask {
        model: id.to_string(),
        name: info.as_ref().map_or_else(|| id.rsplit('/').next().unwrap_or(id).to_string(), Model::short_name),
        tools: info.as_ref().map(|m| m.tools),
        list_price: info.as_ref().map(|m| (m.prompt, m.completion)),
        max_out: info.as_ref().and_then(|m| m.max_out),
        thinks: info.as_ref().map(|m| m.thinks),
        effort: None,
        cheapest: false,
        limit,
        made: Vec::new(),
    }
}

// ---- a turn ----

/// What one turn cost, from what OpenRouter reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spent {
    /// The model's name, as the cost line shows it.
    pub model: String,
    /// Dollars. `None` if a round came back without a cost.
    pub cost: Option<f64>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Of `tokens_out`, the thinking, when the answers said.
    pub tokens_thinking: Option<u64>,
}

impl Spent {
    fn add(&mut self, usage: &Value, first: bool) {
        // `usage.cost` is in every answer
        // (https://openrouter.ai/docs/use-cases/usage-accounting), in
        // credits; a credit is a dollar.
        let c = usage["cost"].as_f64();
        self.cost = match (first, self.cost, c) {
            (true, _, c) => c,
            (false, Some(a), Some(b)) => Some(a + b),
            _ => None,
        };
        self.tokens_in += usage["prompt_tokens"].as_u64().unwrap_or(0);
        self.tokens_out += usage["completion_tokens"].as_u64().unwrap_or(0);
        if let Some(t) = usage["completion_tokens_details"]["reasoning_tokens"].as_u64() {
            self.tokens_thinking = Some(self.tokens_thinking.unwrap_or(0) + t);
        }
    }

    /// The cost line's figure: "$0.0012", or the tokens when no cost came.
    pub fn shown(&self) -> String {
        match self.cost {
            Some(c) => dollars(c),
            None => format!("{} tokens in, {} out (no cost reported)", self.tokens_in, self.tokens_out),
        }
    }
}

impl Spent {
    /// The cost line's words: "$0.0031 · 16,384 out, 15,900 of it
    /// thinking"; without a cost, the tokens in and out.
    pub fn line(&self) -> String {
        if self.cost.is_none() {
            return self.shown();
        }
        let out = u32::try_from(self.tokens_out).map_or_else(|_| self.tokens_out.to_string(), thousands);
        let thinking = self.tokens_thinking.filter(|t| *t > 0).map(|t| format!(", {} of it thinking", u32::try_from(t).map_or_else(|_| t.to_string(), thousands))).unwrap_or_default();
        format!("{} \u{b7} {out} out{thinking}", self.shown())
    }
}

/// "$0.0012": four decimals under a cent, two above.
pub fn dollars(c: f64) -> String {
    if c < 0.01 { format!("${c:.4}") } else { format!("${c:.2}") }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Text(String),
    /// A tool call: its name and arguments.
    ToolCall(String, Value),
    /// The last tool call failed (its ✕); its error went back to the
    /// model in words.
    ToolFailed,
    Error(String),
    /// What the turn did to notes, in words for the next turn (`Changed`
    /// before `Done`, only when it changed some).
    Changed(String),
    /// A note it made (id, title), for the chat's list (`Ask::made`).
    Made(u64, String),
    /// The turn is over; what it cost.
    Done(Spent),
}

/// What the turn needs besides the messages.
#[derive(Debug, Clone)]
pub struct Ask {
    pub model: String,
    /// Its name for the cost line ("DeepSeek V4.1 Flash 1214").
    pub name: String,
    /// Whether the public list says it can use tools (`None`: unknown).
    pub tools: Option<bool>,
    /// The model's list prices (dollars per token), if known: the most an
    /// endpoint may charge is twice these.
    pub list_price: Option<(f64, f64)>,
    /// The most the model writes in one step, if the list says.
    pub max_out: Option<u32>,
    /// Whether the list says it thinks (`None`: unknown).
    pub thinks: Option<bool>,
    /// The thinking level chosen ("high", "low", "none"); `None`: the
    /// model's own, nothing sent.
    pub effort: Option<String>,
    /// "Cheapest host": OpenRouter sorts the allowed hosts by price.
    pub cheapest: bool,
    /// The highest price per question, in dollars.
    pub limit: f64,
    /// The notes this chat made (id, title): one is never made twice.
    pub made: Vec<(u64, String)>,
}

/// The tools in OpenAI's form; `view_image` isn't one (text only).
fn tools() -> Vec<Value> {
    crate::mcp::tool_specs_pub()
        .into_iter()
        .map(|spec| {
            json!({
                "type": "function",
                "function": { "name": spec["name"], "description": spec["description"], "parameters": spec["inputSchema"] }
            })
        })
        .collect()
}

/// One request's body. Always with the privacy switches: only endpoints
/// that keep nothing (`zdr`) and collect nothing (`data_collection`),
/// that can use the tools (`require_parameters`), and none dearer than
/// twice the list price (`max_price`, dollars per million tokens); see
/// https://openrouter.ai/docs/features/provider-routing.
/// What a step may write: at most `MAX_TOKENS`, and at most what's left
/// of the limit after `spent` at twice the list price (`max_price`'s
/// cap), so even a dear model's first step keeps near the limit; at
/// least 256, so it can still say something.
fn step_tokens(ask: &Ask, spent: f64) -> (u32, Cap) {
    let mut n = (MAX_TOKENS, Cap::Most);
    if let Some((_, out)) = ask.list_price.filter(|(_, o)| *o > 0.) {
        let left = ((ask.limit - spent).max(0.) / (2. * out)).floor();
        if left < n.0 as f64 {
            n = ((left as u32).max(256), Cap::Limit);
        }
    }
    if let Some(m) = ask.max_out.filter(|m| *m < n.0) {
        n = (m, Cap::Model);
    }
    n
}

/// What set a step's tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cap {
    Most,
    Limit,
    Model,
}

/// 41666 as "41,666".
fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The room a step had, in words, and what set it.
fn room_words(ask: &Ask, (n, cap): (u32, Cap)) -> String {
    let n = thousands(n);
    match cap {
        Cap::Most => format!("its {n} tokens, the most for one step"),
        Cap::Limit => format!("its {n} tokens for one step, set by your {} limit; you can raise it in Settings \u{2192} AI", dollars(ask.limit)),
        Cap::Model => format!("its {n} tokens, the most this model writes in one step"),
    }
}

/// `last`: the turn's last request, which must answer in words. `spent`:
/// what the turn has cost so far.
pub(crate) fn body(ask: &Ask, messages: &[Value], tools: &[Value], last: bool, spent: f64) -> Value {
    let mut provider = json!({ "zdr": true, "data_collection": "deny", "require_parameters": true });
    if ask.cheapest {
        provider["sort"] = json!("price");
    }
    if let Some((p, c)) = ask.list_price {
        provider["max_price"] = json!({ "prompt": p * 2e6, "completion": c * 2e6 });
    }
    let mut b = json!({
        "model": ask.model,
        "messages": messages,
        "tools": tools,
        "max_tokens": step_tokens(ask, spent).0,
        "provider": provider,
        // Pieces as they're written: a slow step is seen to be working,
        // and Stop closes it within a line.
        "stream": true,
    });
    if last {
        b["tool_choice"] = json!("none");
    }
    // Only to a model the list says thinks, and only a level it knows.
    if let Some(e) = ask.effort.as_deref().filter(|e| ["high", "low", "none"].contains(e)).filter(|_| ask.thinks == Some(true)) {
        b["reasoning"] = json!({ "effort": e });
    }
    b
}

/// An answer's words: a string, or (some hosts) a list of text parts.
fn words_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    }
}

/// One turn: `messages` (the system prompt, the chat since its cut, and
/// the new message) sent, the tools it asks for run, until it answers in
/// words. Stopped (`tx` closed): no further request, no further tool.
// The chat fakes its turns in tests: not called there.
#[cfg_attr(test, allow(dead_code))]
pub fn run_turn(messages: Vec<Value>, ask: &Ask, tx: &async_channel::Sender<Event>) {
    run_turn_with(messages, ask, tx, &crate::mcp::dispatch_pub)
}

/// `run_turn`, its tools run by `dispatch` (tests: a stand-in).
pub(crate) fn run_turn_with(mut messages: Vec<Value>, ask: &Ask, tx: &async_channel::Sender<Event>, dispatch: &dyn Fn(&str, &Value) -> Result<String, String>) {
    let Some(key) = key() else {
        let _ = tx.send_blocking(Event::Error("Add your OpenRouter key in Settings \u{2192} AI first.".into()));
        let _ = tx.send_blocking(Event::Done(Spent::default()));
        return;
    };
    let url = format!("{}/chat/completions", base());
    let mut spent = Spent { model: ask.name.clone(), ..Spent::default() };
    // A turn that stops in words says what it cost so far: there's no
    // reply for the cost line to stand under.
    // What it did to notes, said at the end, whatever ends it.
    let notes = std::cell::RefCell::new(Changed::default());
    let end = |tx: &async_channel::Sender<Event>, spent: &Spent, err: Option<String>| {
        if let Some(said) = notes.borrow().words() {
            let _ = tx.send_blocking(Event::Changed(said));
        }
        if let Some(e) = err {
            let so_far = if spent.tokens_in + spent.tokens_out > 0 || spent.cost.is_some() { format!(" So far: {}.", spent.shown()) } else { String::new() };
            let _ = tx.send_blocking(Event::Error(scrub(&format!("{e}{so_far}"), &key)));
        }
        let _ = tx.send_blocking(Event::Done(spent.clone()));
    };
    if !allowed(&url) {
        return end(tx, &spent, Some("Not OpenRouter's address; nothing was sent.".into()));
    }
    // The price cap is always in the body: without the price, nothing goes.
    if ask.list_price.is_none() {
        return end(tx, &spent, Some("OpenRouter's price for this model couldn't be read, so nothing was sent.".into()));
    }
    if ask.tools == Some(false) {
        return end(tx, &spent, Some(format!("{} can't use tools, which the app needs. Choose another model in Settings \u{2192} AI.", ask.name)));
    }
    let tools = tools();
    let offered: Vec<String> = tools.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect();
    let agent = step_agent();
    // How much room a step has, so a long note comes in parts.
    if let Some(Value::String(system)) = messages.first_mut().filter(|m| m["role"] == "system").map(|m| &mut m["content"]) {
        system.push_str(&format!(
            "\n\nEach of your steps can write about {} tokens, your thinking included. Write a long note in parts: create it with its first part, then add one section per step with append_to_note, and each figure with add_svg in its own step.",
            thousands(step_tokens(ask, 0.).0)
        ));
    }
    // Whether a step wrote to a note: a stop then leaves it unfinished.
    let mut wrote = false;
    let at_the_cap = |wrote: bool, steps: usize| {
        if wrote {
            format!("It stopped after {steps} steps, the most for one answer, with a note unfinished. Ask it to go on with that note, by its title.")
        } else {
            format!("It stopped after {steps} steps, the most for one answer, before it answered. Ask again, perhaps about less at once.")
        }
    };
    // Steps that read so far (`READS`).
    let mut reads = 0;
    // The chat's notes and this turn's: one title, one note.
    let mut made = ask.made.clone();
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    for round in 0..TOTAL {
        let last = reads == READS - 1 || round == TOTAL - 1;
        let room = step_tokens(ask, spent.cost.unwrap_or(0.));
        if tx.is_closed() {
            return;
        }
        if round > 0 {
            match spent.cost {
                Some(c) if c >= ask.limit => {
                    let e = format!("This answer reached your price limit ({}), so it stopped before the next step.", dollars(ask.limit));
                    return end(tx, &spent, Some(e));
                }
                Some(_) => {}
                // Not known: the limit can't be kept past this step.
                None => return end(tx, &spent, Some("OpenRouter didn't say what this step cost, so the answer stopped here to keep to your limit.".into())),
            }
        }
        let started = std::time::Instant::now();
        let r = agent
            .post(&url)
            .set("Authorization", &format!("Bearer {}", key.0))
            .set("X-Title", "Robora")
            .fetch_json(body(ask, &messages, &tools, last, spent.cost.unwrap_or(0.)));
        let (answer, shown): (Value, bool) = match r {
            Ok(r) if (300..400).contains(&r.status()) => return end(tx, &spent, Some(format!("OpenRouter sent the request elsewhere ({}); it wasn't followed.", r.status()))),
            Ok(r) => match read_step(r, started, &|| tx.is_closed(), tx) {
                Ok(v) => v,
                // Stopped: nothing more, said or sent.
                Err(_) if tx.is_closed() => return,
                Err(e) => return end(tx, &spent, Some(e)),
            },
            Err(ureq::Error::Status(code, r)) => {
                let said = r.into_json::<Value>().ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or_default();
                return end(tx, &spent, Some(error_words(code, &said, ask)));
            }
            Err(e) => return end(tx, &spent, Some(network_words(&e))),
        };
        if tx.is_closed() {
            return;
        }
        spent.add(&answer["usage"], round == 0);
        // An error after the answer began comes back as 200.
        if let Some(e) = answer["error"].as_object().or_else(|| answer["choices"][0]["error"].as_object()) {
            let code = e.get("code").and_then(Value::as_u64).unwrap_or(500) as u16;
            let said = e.get("message").and_then(Value::as_str).unwrap_or("");
            return end(tx, &spent, Some(error_words(code, said, ask)));
        }
        let message = answer["choices"][0]["message"].clone();
        let calls = message["tool_calls"].as_array().cloned().unwrap_or_default();
        let cut = answer["choices"][0]["finish_reason"] == "length";
        if cut && !calls.is_empty() {
            // Its last call is cut off: none is run, nor tried again.
            return end(tx, &spent, Some(format!("{} ran out of room while writing to a note ({}); nothing was changed. Ask for it in parts.", ask.name, room_words(ask, room))));
        }
        if calls.is_empty() {
            let words = words_of(&message["content"]);
            if words.trim().is_empty() {
                // Never a silent end.
                let e = if cut {
                    format!("{} ran out of room before it answered ({}). Ask again, perhaps about less at once.", ask.name, room_words(ask, room))
                } else if last {
                    at_the_cap(wrote, round + 1)
                } else {
                    format!("{} ended without an answer. Ask again, perhaps in other words.", ask.name)
                };
                return end(tx, &spent, Some(e));
            }
            // Streamed: already shown, piece by piece.
            if !shown {
                let _ = tx.send_blocking(Event::Text(words));
            }
            let e = cut.then(|| format!("It was cut off here: {} ran out of room ({}).", ask.name, room_words(ask, room)));
            return end(tx, &spent, e);
        }
        if last {
            // Asked to answer, it still wants tools: none run.
            let e = if wrote { at_the_cap(true, round + 1) } else { format!("{} kept asking to read more after {} steps, so it stopped without an answer. Ask again, perhaps about less at once.", ask.name, round) };
            return end(tx, &spent, Some(e));
        }
        // A reasoning model's reasoning goes back with its calls
        // (https://openrouter.ai/docs/use-cases/reasoning-tokens), so it
        // goes on from where it was.
        let mut back = json!({ "role": "assistant", "content": message["content"], "tool_calls": calls });
        for k in ["reasoning", "reasoning_details"] {
            if !message[k].is_null() {
                back[k] = message[k].clone();
            }
        }
        messages.push(back);
        if calls.iter().any(|c| !WRITES.contains(&c["function"]["name"].as_str().unwrap_or(""))) {
            reads += 1;
        }
        for call in calls {
            if tx.is_closed() {
                return;
            }
            let name = call["function"]["name"].as_str().unwrap_or("").to_string();
            let id = call["id"].clone();
            // A string of JSON, as OpenAI has it; some hosts send the object.
            let args = match &call["function"]["arguments"] {
                Value::String(s) => serde_json::from_str::<Value>(s).ok(),
                v @ Value::Object(_) => Some(v.clone()),
                _ => None,
            };
            let twice = (name == "create_note").then(|| args.as_ref().and_then(|a| a["title"].as_str())).flatten().and_then(|t| made.iter().find(|(_, m)| same(m, t)));
            let result = match args {
                // Only what was offered is ever run.
                _ if !offered.contains(&name) => format!("FAILED, nothing was done: there's no tool called {name}"),
                Some(_) if twice.is_some() => {
                    // No step line for it (no ToolCall), so none to mark.
                    let (id, t) = twice.unwrap();
                    format!("FAILED, nothing was done: you already made note {id} \u{201C}{}\u{201D} in this chat. Add to it with append_to_note (id_or_slug \"{id}\") instead of making another.", short_title(t))
                }
                Some(args) => {
                    wrote |= WRITES.contains(&name.as_str());
                    let _ = tx.send_blocking(Event::ToolCall(name.clone(), args.clone()));
                    match dispatch(&name, &args) {
                        Ok(r) => {
                            notes.borrow_mut().note(&name, &args, &r);
                            if name == "create_note"
                                && let (Some(id), Some(t)) = (serde_json::from_str::<Value>(&r).ok().and_then(|v| v["id"].as_u64()), args["title"].as_str())
                            {
                                // In full, for the check; cut only where it's said.
                                made.push((id, t.trim().to_string()));
                                let _ = tx.send_blocking(Event::Made(id, t.trim().to_string()));
                            }
                            r
                        }
                        // Plainly a failure: the model mustn't take it for done.
                        Err(e) => {
                            let _ = tx.send_blocking(Event::ToolFailed);
                            format!("FAILED, nothing was done: {e}")
                        }
                    }
                }
                _ => "FAILED, nothing was done: the arguments weren't JSON".to_string(),
            };
            messages.push(json!({ "role": "tool", "tool_call_id": id, "content": result }));
        }
    }
    end(tx, &spent, Some("Too many steps in one answer; it stopped.".into()))
}

/// A title the AI wrote, as the app repeats it in later turns: trimmed,
/// and at most 120 characters (a runaway title isn't sent again and
/// again).
fn short_title(t: &str) -> String {
    let t = t.trim();
    match t.char_indices().nth(120) {
        Some((at, _)) => format!("{}\u{2026}", &t[..at]),
        None => t.to_string(),
    }
}

/// What a turn's writing steps did to notes, each named as the AI's own
/// call named it (the id or slug it gave, the title it wrote, the id the
/// app gave back): no more than it saw, never a note's text.
#[derive(Default)]
struct Changed {
    /// "made note 1697 “Title”", "added to note 1697", … with how often.
    done: Vec<(String, usize)>,
}

impl Changed {
    fn note(&mut self, tool: &str, args: &Value, result: &str) {
        let id = || args["id_or_slug"].as_str().map(str::to_string).or_else(|| args["id_or_slug"].as_u64().map(|n| n.to_string()));
        let what = match tool {
            "create_note" => {
                let made = serde_json::from_str::<Value>(result).ok().and_then(|v| v["id"].as_u64());
                let title = args["title"].as_str().map(|t| format!(" \u{201C}{}\u{201D}", short_title(t))).unwrap_or_default();
                Some(match made {
                    Some(n) => format!("made note {n}{title}"),
                    None => format!("made a note{title}"),
                })
            }
            "append_to_note" | "insert_after_block" => id().map(|s| format!("added to note {s}")),
            "write_note" | "replace_block" => id().map(|s| format!("changed note {s}")),
            "add_svg" => id().map(|s| format!("added a drawing to note {s}")),
            "add_page" => args["note"].as_str().map(str::to_string).or_else(|| args["note"].as_u64().map(|n| n.to_string())).map(|s| format!("added a page to note {s}")),
            _ => None,
        };
        if let Some(w) = what {
            match self.done.iter_mut().find(|(d, _)| *d == w) {
                Some((_, n)) => *n += 1,
                None => self.done.push((w, 1)),
            }
        }
    }

    fn words(&self) -> Option<String> {
        if self.done.is_empty() {
            return None;
        }
        let parts: Vec<String> = self.done.iter().map(|(w, n)| if *n > 1 { format!("{w} ({n} times)") } else { w.clone() }).collect();
        Some(format!("[In that answer you {}.]", parts.join("; ")))
    }
}

/// An error answer in plain words. The status and OpenRouter's own
/// message (https://openrouter.ai/docs/api-reference/errors).
fn error_words(code: u16, said: &str, ask: &Ask) -> String {
    let lower = said.to_lowercase();
    match code {
        401 => "OpenRouter didn't accept the key. Add it again in Settings \u{2192} AI.".into(),
        402 => "Your OpenRouter account is out of credit. Add credit on openrouter.ai, then send again.".into(),
        429 => "OpenRouter says too many requests just now. Wait a moment, then send again.".into(),
        _ if lower.contains("tool") && (lower.contains("support") || lower.contains("endpoint")) => {
            format!("{} can't use tools, which the app needs. Choose another model in Settings \u{2192} AI.", ask.model)
        }
        503 if lower.contains("routing requirements") || lower.contains("no available") => {
            "No host for this model meets the privacy and price settings.".into()
        }
        _ if lower.contains("price") || lower.contains("max_price") => "No host for this model meets the privacy and price settings.".into(),
        _ if said.is_empty() => format!("OpenRouter answered with an error ({code})."),
        _ => format!("OpenRouter ({code}): {said}"),
    }
}

fn network_words(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Transport(t) => match t.kind() {
            ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed => "Couldn't reach OpenRouter. Check the internet connection, then send again.".into(),
            ureq::ErrorKind::Io => "The connection to OpenRouter broke off or took longer than 2 minutes.".into(),
            ureq::ErrorKind::InsecureRequestHttpsOnly => "Not OpenRouter's address; nothing was sent.".into(),
            k => format!("Couldn't reach OpenRouter ({k})."),
        },
        ureq::Error::Status(code, _) => format!("OpenRouter answered with an error ({code})."),
    }
}

#[cfg(test)]
#[path = "openrouter_tests.rs"]
pub(crate) mod tests;
