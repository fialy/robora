//! The AI relay on the hub (ios-chat.md §1.1, §1.7, step 2a): a paired
//! phone runs a turn with the Mac's AI. `net` doesn't know the app: the Mac
//! implements `AiRelay`, and answers through a `Mailbox` with a deadline,
//! so sync never waits behind the UI.
//!
//! - `POST /v1/ai/turns` `{message, note, chat, line, hlc}` → `{turn}`.
//!   `chat`, `line` and `hlc` (2b) come together or not at all: the phone's
//!   chat, its line's uid and clock time, so the Mac answers in that chat
//!   and its copy of the line is the phone's. Without them, a new chat.
//! - `GET /v1/ai/turns/<n>/events?after=<k>` → `{events: [{n, kind, …}], done}`,
//!   a long poll on a waiter thread (at most `MAX_WAITERS`), never the hub's.
//! - `POST /v1/ai/turns/<n>/stop` → `{}`.
//! - `POST /v1/ai/asks/<id>` `{yes}` → `{}`, or 410 when already settled.
//!
//! Errors: 400 bad fields (and `clock`), 403 `relay_off`, 404 not this
//! device's (or no such) turn, 409 `busy`, `line_conflict`, `answered`,
//! `behind` or `chats_not_ready`, 410 `gone` or `chat_gone`, 503 `mac_busy`.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A message's most bytes: the same as the phone's own limit.
pub const MESSAGE_MAX: usize = learning_skills_store::change::CHAT_SEND_MAX;
/// A turn's events, at most this many bytes of text and tool lines.
pub const LOG_MAX_BYTES: usize = 2 << 20;
/// How long the hub waits for the Mac's main thread.
pub const MAIN_DEADLINE: Duration = Duration::from_secs(2);
/// Long polls waiting at once; more are answered at once.
pub const MAX_WAITERS: usize = 2;
/// A long poll's wait for a new event.
pub const POLL_WAIT: Duration = Duration::from_secs(25);

/// What a phone sees of a turn.
#[derive(Clone, Debug, PartialEq)]
pub enum RelayEvent {
    Text(String),
    /// A tool step; `label` ("Searching for “x”…") when the Mac saw its
    /// call (an added field: older phones read `text`).
    Tool { name: String, label: Option<String> },
    Ask { id: u64, words: String, delete: bool },
    Asked { id: u64 },
    Error(String),
    /// Past `LOG_MAX_BYTES`: the rest is in the chat on the Mac.
    Truncated,
    Done,
}

impl RelayEvent {
    fn to_json(&self, n: usize) -> Value {
        match self {
            RelayEvent::Text(t) => json!({ "n": n, "kind": "text", "text": t }),
            RelayEvent::Tool { name, label: None } => json!({ "n": n, "kind": "tool", "text": name }),
            RelayEvent::Tool { name, label: Some(l) } => json!({ "n": n, "kind": "tool", "text": name, "label": l }),
            RelayEvent::Ask { id, words, delete } => json!({ "n": n, "kind": "ask", "id": id, "words": words, "delete": delete }),
            RelayEvent::Asked { id } => json!({ "n": n, "kind": "asked", "id": id }),
            RelayEvent::Error(t) => json!({ "n": n, "kind": "error", "text": t }),
            RelayEvent::Truncated => json!({ "n": n, "kind": "truncated", "text": "The rest is in the chat on your Mac." }),
            RelayEvent::Done => json!({ "n": n, "kind": "done" }),
        }
    }
}

#[derive(Default)]
struct Log {
    events: Vec<RelayEvent>,
    bytes: usize,
    truncated: bool,
    done_at: Option<Instant>,
}

/// A turn's events, numbered from 1, for any number of long polls.
#[derive(Default)]
pub struct TurnLog {
    inner: Mutex<Log>,
    cond: Condvar,
}

impl TurnLog {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Add an event; text past `LOG_MAX_BYTES` becomes one `Truncated`.
    pub fn push(&self, e: RelayEvent) {
        let mut l = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if l.done_at.is_some() {
            return;
        }
        let size = match &e {
            RelayEvent::Text(t) => t.len(),
            RelayEvent::Tool { name, label } => name.len() + label.as_ref().map_or(0, String::len),
            _ => 0,
        };
        if size > 0 {
            if l.truncated {
                return;
            }
            if l.bytes + size > LOG_MAX_BYTES {
                l.truncated = true;
                l.events.push(RelayEvent::Truncated);
                self.cond.notify_all();
                return;
            }
            l.bytes += size;
        }
        if matches!(e, RelayEvent::Done) {
            l.done_at = Some(Instant::now());
        }
        l.events.push(e);
        self.cond.notify_all();
    }

    /// The events after `after`, waiting up to `wait` for one; and
    /// whether the turn is done.
    pub fn after(&self, after: usize, wait: Duration) -> (Vec<(usize, RelayEvent)>, bool) {
        let end = Instant::now() + wait;
        let mut l = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        while l.events.len() <= after && l.done_at.is_none() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            l = self.cond.wait_timeout(l, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let list = l.events.iter().enumerate().skip(after).map(|(i, e)| (i + 1, e.clone())).collect();
        (list, l.done_at.is_some())
    }

    /// Done more than `keep` ago: the Mac forgets it.
    pub fn done_longer_than(&self, keep: Duration) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).done_at.is_some_and(|t| t.elapsed() > keep)
    }
}

/// Why a turn didn't start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A turn is running (the panel's or a phone's): 409.
    Busy,
    /// The relay is off, or the Mac has no AI: 403.
    Off,
    /// The main thread didn't answer in time: 503.
    MacBusy,
    /// 2b, the phone's line refused (nothing written): its chat was
    /// deleted on the Mac, 410.
    Gone,
    /// Its uid is another chat's or another line's: 409.
    Taken,
    /// It has an answer already: 409.
    Answered,
    /// The chat has lines on the Mac the phone hadn't seen: 409.
    Behind,
    /// Its clock time is more than a day ahead of the Mac's: 400.
    FarAhead,
    /// The Mac's chats aren't converted for sync: 409.
    NotReady,
    /// No AI is chosen on the Mac right now: 403.
    NoAi,
    /// The Mac's AI doesn't answer for the phone: the AI on this Mac
    /// (`local`), or OpenRouter: 403.
    NotForPhone { local: bool },
}

/// The phone's line a turn answers (2b): checked here, taken by the Mac.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneLine {
    /// The chat's uid.
    pub chat: String,
    /// The line's uid.
    pub line: String,
    /// Its clock time, as the phone stored it.
    pub hlc: String,
}

/// The main thread didn't answer in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacBusy;

/// The Mac's side of the relay.
pub trait AiRelay: Send + Sync {
    /// "claude" or "ollama"; None while the relay is off (or no AI, or
    /// no phone paired).
    fn provider(&self) -> Option<String>;
    /// `line`: the phone's line in its chat (2b); none, a new chat.
    fn start(&self, device: &str, message: String, note: Option<String>, line: Option<PhoneLine>) -> Result<u64, StartError>;
    /// Ok(false): this device has no such running turn.
    fn stop(&self, device: &str, turn: u64) -> Result<bool, MacBusy>;
    /// Ok(false): no such question for this device, or settled already.
    fn answer(&self, device: &str, ask: u64, yes: bool) -> Result<bool, MacBusy>;
    /// This device's turn's events (None: not its turn, or forgotten).
    fn log(&self, device: &str, turn: u64) -> Option<Arc<TurnLog>>;
    /// The phone was unpaired: end its turn.
    fn device_removed(&self, device: &str);
}

/// A question for another thread, and where its answer goes.
pub struct Letter<Q, R> {
    pub question: Q,
    deadline: Instant,
    reply: std::sync::mpsc::Sender<R>,
}

impl<Q, R> Letter<Q, R> {
    /// Past its deadline: the asker has gone; don't act on it.
    pub fn late(&self) -> bool {
        Instant::now() > self.deadline
    }

    pub fn answer(self, r: R) {
        let _ = self.reply.send(r);
    }

    /// Answer with what `f` makes of the question.
    pub fn answer_with(self, f: impl FnOnce(Q) -> R) {
        let r = f(self.question);
        let _ = self.reply.send(r);
    }
}

/// Questions for the Mac's main thread, each with a deadline.
pub struct Mailbox<Q, R> {
    tx: async_channel::Sender<Letter<Q, R>>,
}

impl<Q, R> Clone for Mailbox<Q, R> {
    fn clone(&self) -> Self {
        Self { tx: self.tx.clone() }
    }
}

impl<Q, R> Mailbox<Q, R> {
    pub fn new() -> (Self, async_channel::Receiver<Letter<Q, R>>) {
        let (tx, rx) = async_channel::unbounded();
        (Self { tx }, rx)
    }

    /// Say, without waiting for an answer (from the thread that answers,
    /// say: it would wait for itself).
    pub fn tell(&self, question: Q) {
        let (reply, _) = std::sync::mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(3600);
        let _ = self.tx.try_send(Letter { question, deadline, reply });
    }

    /// Ask, and wait at most `wait` for the answer.
    pub fn ask(&self, question: Q, wait: Duration) -> Result<R, MacBusy> {
        let (reply, answer) = std::sync::mpsc::channel();
        let deadline = Instant::now() + wait;
        self.tx.try_send(Letter { question, deadline, reply }).map_err(|_| MacBusy)?;
        answer.recv_timeout(wait).map_err(|_| MacBusy)
    }
}

/// What the hub keeps for the relay.
pub(crate) struct Relay {
    pub ai: Option<Arc<dyn AiRelay>>,
    pub waiters: Arc<AtomicUsize>,
    pub poll_wait: Duration,
}

/// `hello`'s `ai` field.
/// `paired`: a phone is paired (until then the relay isn't offered).
pub(crate) fn hello_field(r: &Relay, paired: bool) -> Value {
    match r.ai.as_ref().filter(|_| paired).and_then(|a| a.provider()) {
        Some(p) => json!({ "relay": true, "provider": p }),
        None => Value::Null,
    }
}

/// A note's uid as the phone may send it: 1 to 64 printable ASCII
/// characters, no spaces (it's looked up, never a path).
pub fn valid_note_uid(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}

/// A uid as made for chats and lines: 36 characters, lowercase hex in
/// 8-4-4-4-12 groups.
pub fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
}

/// Bad fields, as (code, message).
type Bad = (&'static str, String);

fn fields(body: &Value, allowed: &[&str]) -> Result<(), Bad> {
    let Some(o) = body.as_object() else { return Err(("bad_request", "expected a JSON object".into())) };
    match o.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(("unknown_field", format!("unknown field {k:?}"))),
        None => Ok(()),
    }
}

/// `POST /v1/ai/turns`'s body, checked.
pub(crate) fn turn_body(body: &Value) -> Result<(String, Option<String>, Option<PhoneLine>), Bad> {
    fields(body, &["message", "note", "chat", "line", "hlc"])?;
    let message = match body.get("message") {
        Some(Value::String(m)) if !m.trim().is_empty() && m.len() <= MESSAGE_MAX => m.clone(),
        Some(Value::String(m)) if m.len() > MESSAGE_MAX => return Err(("too_big", "a message is at most 32 KB".into())),
        _ => return Err(("bad_request", "message: the text to send".into())),
    };
    let note = match body.get("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) if valid_note_uid(u) => Some(u.clone()),
        _ => return Err(("bad_request", "note: a note's uid, or null".into())),
    };
    let given = |k: &str| body.get(k).filter(|v| !v.is_null());
    let line = match (given("chat"), given("line"), given("hlc")) {
        (None, None, None) => None,
        (Some(Value::String(chat)), Some(Value::String(line)), Some(Value::String(hlc)))
            if valid_uuid(chat) && valid_uuid(line) && learning_skills_store::hlc::Hlc::parse(hlc).is_some() =>
        {
            Some(PhoneLine { chat: chat.clone(), line: line.clone(), hlc: hlc.clone() })
        }
        _ => return Err(("bad_request", "chat, line and hlc: the chat's and the line's uids and the line's clock time, all three or none".into())),
    };
    Ok((message, note, line))
}

/// `POST /v1/ai/asks/<id>`'s body, checked.
pub(crate) fn ask_body(body: &Value) -> Result<bool, Bad> {
    fields(body, &["yes"])?;
    body.get("yes").and_then(Value::as_bool).ok_or(("bad_request", "yes: true or false".into()))
}

/// The `/v1/ai/…` path, parsed.
#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    Turns,
    Events(u64),
    Stop(u64),
    Ask(u64),
}

pub(crate) fn route(post: bool, path: &str) -> Option<Route> {
    let rest = path.strip_prefix("/v1/ai/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let num = |s: &str| s.parse::<u64>().ok().filter(|_| s.bytes().all(|b| b.is_ascii_digit()));
    match (post, parts.as_slice()) {
        (true, ["turns"]) => Some(Route::Turns),
        (false, ["turns", n, "events"]) => num(n).map(Route::Events),
        (true, ["turns", n, "stop"]) => num(n).map(Route::Stop),
        (true, ["asks", n]) => num(n).map(Route::Ask),
        _ => None,
    }
}

/// The events answer.
pub(crate) fn events_json(list: &[(usize, RelayEvent)], done: bool) -> Value {
    json!({ "events": list.iter().map(|(n, e)| e.to_json(*n)).collect::<Vec<_>>(), "done": done })
}

/// Take a waiter's place, if one is free.
pub(crate) fn take_waiter(w: &AtomicUsize) -> bool {
    let mut n = w.load(Ordering::SeqCst);
    while n < MAX_WAITERS {
        match w.compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(now) => n = now,
        }
    }
    false
}
