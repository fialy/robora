//! The one streamed request to another AI on this Mac: `POST
//! /v1/chat/completions`, over a socket of our own (local-ai.md §2, the
//! researcher's option B). `ureq` can't let Stop close a connection that
//! waits for its first header, so this one does: every read waits at most
//! `POLL`, then looks at Stop; on Stop the socket is dropped (closed).
//!
//! It connects only to an address the `loopback` resolver gives, after
//! `check_address`, never to a name; one method, one path. The same caps
//! as every other answer: `MAX_ANSWER` in all, `MAX_LINE` a line, at most
//! `MAX_HEAD` of headers in `MAX_HEAD_LINES` lines, no redirect followed.
//! Nothing of what goes or comes is logged.

use super::{MAX_ANSWER, MAX_LINE, check_address, loopback};
use serde_json::Value;
use std::cell::Cell;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const MAX_HEAD: usize = 16 * 1024;
pub const MAX_HEAD_LINES: usize = 100;
/// How long a read waits before it looks at Stop.
pub const POLL: Duration = Duration::from_millis(250);
const CONNECT_WAIT: Duration = Duration::from_secs(2);
/// An error's body, read for its words.
const MAX_ERROR_BODY: usize = 64 * 1024;

/// How long nothing may come: before the first byte of the answer's body
/// (a long note takes a while to read), and between bytes after it.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub first_word: Duration,
    pub between_words: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { first_word: Duration::from_secs(5 * 60), between_words: Duration::from_secs(60) }
    }
}

pub const NO_FIRST_WORD: &str = "The program didn\u{2019}t start answering within 5 minutes, so the turn was stopped.";
pub const WENT_SILENT: &str = "The program stopped answering for a minute, so the turn was stopped.";

/// How a request ended other than well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Stop was pressed: nothing to say.
    Stopped,
    /// What to tell him.
    Words(String),
}

impl From<String> for Failure {
    fn from(s: String) -> Self {
        Failure::Words(s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Stopped,
    NoFirstWord,
    Silent,
}

/// A reader whose reads wait at most `POLL` each, looking at Stop and the
/// limits in between; what ended it is kept in `end`.
struct Polled<R, S> {
    inner: R,
    stopped: S,
    limits: Limits,
    since: Instant,
    started: Rc<Cell<bool>>,
    end: Rc<Cell<Option<End>>>,
}

fn ended(e: End, end: &Cell<Option<End>>) -> io::Error {
    end.set(Some(e));
    io::Error::other("ended")
}

impl<R: Read, S: Fn() -> bool> Read for Polled<R, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if (self.stopped)() {
                return Err(ended(End::Stopped, &self.end));
            }
            match self.inner.read(buf) {
                Ok(n) => {
                    self.since = Instant::now();
                    return Ok(n);
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {
                    let (limit, why) = if self.started.get() { (self.limits.between_words, End::Silent) } else { (self.limits.first_word, End::NoFirstWord) };
                    if self.since.elapsed() >= limit {
                        return Err(ended(why, &self.end));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// Our own errors carry their words; any other is a broken answer.
fn bad(words: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, words.to_string())
}

/// The answer's status and how its body is framed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub status: u16,
    pub framing: Framing,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Framing {
    Chunked,
    Length(u64),
    Close,
}

/// One line of the head, `\n` ended, within what's left of `MAX_HEAD`.
fn head_line(r: &mut impl BufRead, used: &mut usize) -> io::Result<String> {
    let mut line = Vec::new();
    let left = (MAX_HEAD - *used) as u64;
    let n = r.take(left + 1).read_until(b'\n', &mut line)?;
    *used += n;
    if *used > MAX_HEAD {
        return Err(bad("The program\u{2019}s answer has too many headers."));
    }
    if n == 0 || !line.ends_with(b"\n") {
        return Err(bad("The program\u{2019}s answer broke off."));
    }
    Ok(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string())
}

/// The status line and headers; 1xx answers before it are skipped.
pub(crate) fn read_head(r: &mut impl BufRead) -> io::Result<Head> {
    let mut used = 0usize;
    let mut lines = 0usize;
    loop {
        let status_line = head_line(r, &mut used)?;
        lines += 1;
        let mut parts = status_line.splitn(3, ' ');
        let (Some(version), Some(code)) = (parts.next(), parts.next()) else {
            return Err(bad("That address didn\u{2019}t answer like an AI program."));
        };
        let status: u16 = match (version.starts_with("HTTP/1."), code.len() == 3, code.parse()) {
            (true, true, Ok(c)) if (100..600).contains(&c) => c,
            _ => return Err(bad("That address didn\u{2019}t answer like an AI program.")),
        };
        let (mut chunked, mut length) = (false, None);
        loop {
            let line = head_line(r, &mut used)?;
            lines += 1;
            if lines > MAX_HEAD_LINES {
                return Err(bad("The program\u{2019}s answer has too many headers."));
            }
            if line.is_empty() {
                break;
            }
            let Some((name, value)) = line.split_once(':') else {
                return Err(bad("That address didn\u{2019}t answer like an AI program."));
            };
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
            if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if name == "content-length" {
                length = Some(value.parse::<u64>().map_err(|_| bad("That address didn\u{2019}t answer like an AI program."))?);
            }
        }
        if (100..200).contains(&status) && status != 101 {
            continue;
        }
        let framing = if chunked {
            Framing::Chunked
        } else if let Some(n) = length {
            if n > MAX_ANSWER as u64 {
                return Err(bad("The program\u{2019}s answer is too long."));
            }
            Framing::Length(n)
        } else {
            Framing::Close
        };
        return Ok(Head { status, framing });
    }
}

/// A body as its framing says, as plain bytes.
pub(crate) struct Body<R> {
    inner: R,
    framing: Framing,
    /// Chunked: what's left of this chunk; Length: what's left in all.
    left: u64,
    done: bool,
    started: Rc<Cell<bool>>,
}

impl<R: BufRead> Body<R> {
    pub(crate) fn new(inner: R, framing: Framing) -> Self {
        let left = if let Framing::Length(n) = framing { n } else { 0 };
        Body { inner, done: matches!(framing, Framing::Length(0)), framing, left, started: Rc::new(Cell::new(false)) }
    }

    /// `\r\n`, exactly.
    fn crlf(&mut self) -> io::Result<()> {
        let mut two = [0u8; 2];
        self.inner.read_exact(&mut two).map_err(|_| bad("The program\u{2019}s answer broke off."))?;
        if &two != b"\r\n" {
            return Err(bad("That address didn\u{2019}t answer like an AI program."));
        }
        Ok(())
    }

    /// The next chunk's size; 0 ends the body (its trailers are read).
    fn chunk_size(&mut self) -> io::Result<u64> {
        let mut line = Vec::new();
        self.inner.by_ref().take(1025).read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\r\n") || line.len() > 1024 {
            return Err(bad("That address didn\u{2019}t answer like an AI program."));
        }
        let text = String::from_utf8_lossy(&line[..line.len() - 2]).to_string();
        let hex = text.split(';').next().unwrap_or("").trim();
        if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad("That address didn\u{2019}t answer like an AI program."));
        }
        let size = u64::from_str_radix(hex, 16).map_err(|_| bad("That address didn\u{2019}t answer like an AI program."))?;
        if size > MAX_ANSWER as u64 {
            return Err(bad("The program\u{2019}s answer is too long."));
        }
        if size == 0 {
            let mut used = 0usize;
            for _ in 0..MAX_HEAD_LINES {
                if head_line(&mut self.inner, &mut used)?.is_empty() {
                    return Ok(0);
                }
            }
            return Err(bad("The program\u{2019}s answer has too many headers."));
        }
        Ok(size)
    }
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        match self.framing {
            Framing::Close => {
                let n = self.inner.read(buf)?;
                self.started.set(self.started.get() || n > 0);
                Ok(n)
            }
            Framing::Length(_) => {
                let want = buf.len().min(self.left as usize);
                let n = self.inner.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(bad("The program\u{2019}s answer broke off."));
                }
                self.started.set(true);
                self.left -= n as u64;
                self.done = self.left == 0;
                Ok(n)
            }
            Framing::Chunked => {
                if self.left == 0 {
                    let size = self.chunk_size()?;
                    if size == 0 {
                        self.done = true;
                        return Ok(0);
                    }
                    self.left = size;
                }
                let want = buf.len().min(self.left as usize);
                let n = self.inner.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(bad("The program\u{2019}s answer broke off."));
                }
                self.started.set(true);
                self.left -= n as u64;
                if self.left == 0 {
                    self.crlf()?;
                }
                Ok(n)
            }
        }
    }
}

/// An error answer's words: what the program said, made plain where we
/// know it.
pub(crate) fn error_words(status: u16, said: &str) -> String {
    if matches!(status, 401 | 403) {
        return "This program asks for a key. Robora can\u{2019}t use one yet.".into();
    }
    let message = serde_json::from_str::<Value>(said)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).map(str::to_string))
        .unwrap_or_default();
    plain_error(Some(status), &message)
}

/// The program's own error message, in plain words.
pub(crate) fn plain_error(status: Option<u16>, message: &str) -> String {
    let m = message.to_lowercase();
    if m.contains("context") && ["length", "exceed", "too long", "overflow", "tokens", "size"].iter().any(|w| m.contains(w)) {
        return "Your question and the notes it brings are longer than this model takes. Nothing was cut: ask about less at once, or load the model with a longer context in the program.".into();
    }
    if ["no model", "model not loaded", "no models loaded", "model is not loaded", "not loaded"].iter().any(|w| m.contains(w)) {
        return "No model is loaded in the program. Load one there, then send your message again.".into();
    }
    let said: String = message.chars().take(200).collect();
    match (status, said.trim().is_empty()) {
        (Some(c), true) => format!("The program answered with an error ({c})."),
        (Some(c), false) => format!("The program answered with an error ({c}): {}", said.trim()),
        (None, _) => format!("The program stopped with an error: {}", said.trim()),
    }
}

/// Our own words from an io error; any other is a broken answer.
fn io_words(e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::InvalidData { e.to_string() } else { "The program\u{2019}s answer broke off.".into() }
}

/// POST `body` to `{base}/v1/chat/completions` and hand each line of the
/// streamed answer to `each`. Stop (`stopped`) closes the connection
/// within `POLL`, whatever it's waiting for.
pub fn post_stream(base: &str, body: &[u8], stopped: impl Fn() -> bool, limits: Limits, each: impl FnMut(&str) -> Result<(), String>) -> Result<(), Failure> {
    let base = check_address(base)?;
    let authority = base.trim_start_matches("http://");
    let netloc = if authority.ends_with(']') || !authority.contains(':') { format!("{authority}:80") } else { authority.to_string() };
    let addrs = loopback(&netloc).map_err(|_| "Only a program on this Mac: localhost, 127.0.0.1 or [::1].".to_string())?;
    let nothing = || Failure::Words(format!("Nothing is listening at {base}. Is the program running, with its server on?"));
    let mut tcp = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, CONNECT_WAIT).ok()).ok_or_else(nothing)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(POLL)).map_err(|_| nothing())?;
    tcp.set_write_timeout(Some(POLL)).map_err(|_| nothing())?;
    let host = authority;
    let mut request = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body);
    // Written in pieces, looking at Stop between them.
    let since = Instant::now();
    let mut off = 0;
    while off < request.len() {
        if stopped() {
            return Err(Failure::Stopped);
        }
        match tcp.write(&request[off..]) {
            Ok(0) => return Err(nothing()),
            Ok(n) => off += n,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {
                if since.elapsed() >= limits.first_word {
                    return Err(Failure::Words(NO_FIRST_WORD.into()));
                }
            }
            Err(_) => return Err(nothing()),
        }
    }
    let end = Rc::new(Cell::new(None));
    let started = Rc::new(Cell::new(false));
    let polled = Polled { inner: tcp, stopped, limits, since: Instant::now(), started: started.clone(), end: end.clone() };
    let mut r = BufReader::new(polled);
    let why = |e: &io::Error| match end.get() {
        Some(End::Stopped) => Failure::Stopped,
        Some(End::NoFirstWord) => Failure::Words(NO_FIRST_WORD.into()),
        Some(End::Silent) => Failure::Words(WENT_SILENT.into()),
        None => Failure::Words(io_words(e)),
    };
    let head = read_head(&mut r).map_err(|e| why(&e))?;
    if (300..400).contains(&head.status) {
        return Err(Failure::Words(format!("The program at {base} answered with a redirect, which isn\u{2019}t followed.")));
    }
    let mut body = Body::new(r, head.framing);
    body.started = started;
    if !(200..300).contains(&head.status) {
        let mut said = Vec::new();
        let _ = body.by_ref().take(MAX_ERROR_BODY as u64).read_to_end(&mut said);
        if end.get() == Some(End::Stopped) {
            return Err(Failure::Stopped);
        }
        return Err(Failure::Words(error_words(head.status, &String::from_utf8_lossy(&said))));
    }
    lines(body, each).map_err(|e| match e {
        LineError::Read(e) => why(&e),
        LineError::Words(w) => Failure::Words(w),
    })
}

pub(crate) enum LineError {
    Read(io::Error),
    Words(String),
}

/// Each `\n`-ended line of `r`, whole bytes first (a letter cut between
/// two reads is put together), to `MAX_LINE` a line and `MAX_ANSWER` in all.
pub(crate) fn lines(r: impl Read, mut each: impl FnMut(&str) -> Result<(), String>) -> Result<(), LineError> {
    let mut r = BufReader::new(r);
    let (mut total, mut line) = (0usize, Vec::new());
    loop {
        line.clear();
        let n = (&mut r).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line).map_err(LineError::Read)?;
        if n == 0 {
            return Ok(());
        }
        if line.len() > MAX_LINE {
            return Err(LineError::Words("A line of the program\u{2019}s answer is too long.".into()));
        }
        total += n;
        if total > MAX_ANSWER {
            return Err(LineError::Words("The program\u{2019}s answer is too long.".into()));
        }
        each(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n'])).map_err(LineError::Words)?;
    }
}

// ---- putting the streamed answer together ----

/// One tool call as it came in pieces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Partial {
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

/// A tool call, whole and checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// The arguments as sent back (the text the model wrote).
    pub raw: String,
    /// The arguments, or why they can't be used (the model is told).
    pub args: Result<Value, String>,
}

/// The streamed lines of one answer, put together: its text, as it
/// comes, and its tool calls by `index`. `reasoning_content` is neither
/// shown nor kept.
#[derive(Debug, Default)]
pub struct Assembler {
    pub text: String,
    calls: Vec<(u64, Partial)>,
    pub done: bool,
}

pub const MAX_CALLS: usize = 16;

impl Assembler {
    /// One line: `Ok(Some(text))` for new text to show.
    pub fn line(&mut self, line: &str) -> Result<Option<String>, String> {
        let Some(data) = line.strip_prefix("data:") else { return Ok(None) };
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        if data.is_empty() {
            return Ok(None);
        }
        let v: Value = serde_json::from_str(data).map_err(|_| "The program\u{2019}s answer couldn\u{2019}t be read.".to_string())?;
        if let Some(e) = v.get("error") {
            let message = e["message"].as_str().or(e.as_str()).unwrap_or("");
            return Err(plain_error(None, message));
        }
        let Some(choice) = v["choices"].get(0) else { return Ok(None) };
        if choice["finish_reason"].as_str().is_some_and(|r| !r.is_empty()) {
            self.done = true;
        }
        let delta = &choice["delta"];
        if let Some(calls) = delta["tool_calls"].as_array() {
            for piece in calls {
                let Some(index) = piece["index"].as_u64() else {
                    return Err("The program sent a tool call without its number, so the turn was stopped.".into());
                };
                let at = match self.calls.iter().position(|(i, _)| *i == index) {
                    Some(at) => at,
                    None => {
                        if self.calls.len() >= MAX_CALLS {
                            return Err("The program asked for too many tools at once, so the turn was stopped.".into());
                        }
                        self.calls.push((index, Partial::default()));
                        self.calls.len() - 1
                    }
                };
                let p = &mut self.calls[at].1;
                if let Some(id) = piece["id"].as_str().filter(|s| !s.is_empty()) {
                    match &p.id {
                        Some(old) if old != id => return Err("The program sent two tool calls with one number, so the turn was stopped.".into()),
                        _ => p.id = Some(id.to_string()),
                    }
                }
                if let Some(name) = piece["function"]["name"].as_str().filter(|s| !s.is_empty()) {
                    match &p.name {
                        Some(old) if old != name => return Err("The program sent two tool calls with one number, so the turn was stopped.".into()),
                        _ => p.name = Some(name.to_string()),
                    }
                }
                if let Some(a) = piece["function"]["arguments"].as_str() {
                    p.arguments.push_str(a);
                    if p.arguments.len() > MAX_LINE {
                        return Err("A tool call from the program is too long, so the turn was stopped.".into());
                    }
                }
            }
        }
        match delta["content"].as_str().filter(|s| !s.is_empty()) {
            Some(t) => {
                self.text.push_str(t);
                Ok(Some(t.to_string()))
            }
            None => Ok(None),
        }
    }

    /// The tool calls, once the answer has ended. A call without its id
    /// or name ends the turn; arguments that aren't a JSON object are told
    /// to the model, and that call isn't run.
    pub fn calls(&self) -> Result<Vec<Call>, String> {
        let mut out = Vec::new();
        for (_, p) in &self.calls {
            let (Some(id), Some(name)) = (&p.id, &p.name) else {
                return Err("The program sent a tool call without its name or id, so the turn was stopped.".into());
            };
            let raw = if p.arguments.trim().is_empty() { "{}".to_string() } else { p.arguments.clone() };
            let args = match serde_json::from_str::<Value>(&raw) {
                Ok(v) if v.is_object() => Ok(v),
                _ => Err(format!("Error: the arguments for {name} weren\u{2019}t a JSON object, so it wasn\u{2019}t run. Call it again with JSON arguments.")),
            };
            out.push(Call { id: id.clone(), name: name.clone(), raw, args });
        }
        Ok(out)
    }
}

// ---- one turn ----

/// What one turn tells the panel, as it comes.
#[derive(Debug, Clone, PartialEq)]
pub enum LocalEvent {
    /// More of the answer's text.
    Text(String),
    /// A tool the model asked for, before it runs.
    ToolCall(String, Value),
    Error(String),
    /// The turn ended: the history to keep for the next one.
    Done(Vec<Value>),
}

pub const MAX_ROUNDS: usize = 8;
/// The stream ended without `[DONE]` or a `finish_reason`: the program
/// stopped in the middle.
pub const CUT_OFF: &str = "The answer was cut off.";
pub const TOO_MANY_ROUNDS: &str = "The model kept asking for tools, so the turn was stopped after 8 rounds.";

/// The tools, in the shape `/v1/chat/completions` takes.
pub fn tools_from(specs: Vec<Value>) -> Vec<Value> {
    specs
        .into_iter()
        .map(|spec| {
            serde_json::json!({
                "type": "function",
                "function": { "name": spec["name"], "description": spec["description"], "parameters": spec["inputSchema"] }
            })
        })
        .collect()
}

/// Whom a turn asks, and how.
#[derive(Clone, Copy, Debug)]
pub struct Asking<'a> {
    /// The checked address, `http://host[:port]`.
    pub base: &'a str,
    pub model: &'a str,
    /// `tools_from`'s.
    pub tools: &'a [Value],
    pub limits: Limits,
}

/// One user turn: streamed, its tool calls run when each answer has ended
/// and sent back, at most `MAX_ROUNDS` rounds. A closed `tx` is Stop:
/// the connection is closed within `POLL`, nothing more is run or said.
/// `reasoning_content` is neither shown nor kept.
pub fn run_turn(
    user_msg: &str,
    asking: Asking,
    history: &mut Vec<Value>,
    dispatch: impl Fn(&str, &Value) -> Result<String, String>,
    tx: &async_channel::Sender<LocalEvent>,
) {
    let Asking { base, model, tools, limits } = asking;
    use serde_json::json;
    history.push(json!({ "role": "user", "content": user_msg }));
    let fail = |words: String, history: &mut Vec<Value>| {
        let _ = tx.send_blocking(LocalEvent::Error(words));
        let _ = tx.send_blocking(LocalEvent::Done(std::mem::take(history)));
    };
    for _ in 0..MAX_ROUNDS {
        if tx.is_closed() {
            return;
        }
        let body = json!({ "model": model, "messages": history, "tools": tools, "stream": true });
        let body = serde_json::to_vec(&body).unwrap_or_default();
        let mut answer = Assembler::default();
        let got = post_stream(base, &body, || tx.is_closed(), limits, |line| {
            if let Some(text) = answer.line(line)? {
                let _ = tx.send_blocking(LocalEvent::Text(text));
            }
            Ok(())
        });
        match got {
            Err(Failure::Stopped) => return,
            Err(Failure::Words(w)) => return fail(w, history),
            Ok(()) => {}
        }
        if tx.is_closed() {
            return;
        }
        // Neither said as finished nor run.
        if !answer.done {
            return fail(CUT_OFF.into(), history);
        }
        let calls = match answer.calls() {
            Ok(c) => c,
            Err(w) => return fail(w, history),
        };
        let mut message = json!({ "role": "assistant", "content": answer.text });
        if !calls.is_empty() {
            message["tool_calls"] = calls
                .iter()
                .map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.raw } }))
                .collect();
        }
        history.push(message);
        if calls.is_empty() {
            let _ = tx.send_blocking(LocalEvent::Done(std::mem::take(history)));
            return;
        }
        for call in calls {
            if tx.is_closed() {
                return;
            }
            let offered = tools.iter().any(|t| t["function"]["name"].as_str() == Some(call.name.as_str()));
            let result = match &call.args {
                _ if !offered => format!("Error: there\u{2019}s no tool called {} here.", call.name),
                Ok(args) => {
                    let _ = tx.send_blocking(LocalEvent::ToolCall(call.name.clone(), args.clone()));
                    dispatch(&call.name, args).unwrap_or_else(|e| e)
                }
                Err(told) => told.clone(),
            };
            history.push(json!({ "role": "tool", "tool_call_id": call.id, "content": result }));
        }
    }
    fail(TOO_MANY_ROUNDS.into(), history)
}

#[cfg(test)]
#[path = "local_ai_stream_tests.rs"]
mod tests;
