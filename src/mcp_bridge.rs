//! The AI's note tools go through the running app: one writer.
//!
//! While the app runs, it listens on a Unix socket in its app-support
//! folder (`mcp.sock`, mode 0600), next to a random token (`mcp.token`,
//! 0600). `--mcp-server` (`mcp::run`) sends each `tools/call` there:
//!
//! ```text
//! → {"token":"<hex>"}
//! → {"tool":"create_note","args":{…}}
//! ← {"ok":[…parts…]}   or   {"err":"…"}
//! ```
//!
//! one connection per call. The app applies the call on its main thread
//! to its own `Library` (`mcp::apply`), saves it the way it saves
//! anything, and shows the open note again if the call changed it, the
//! caret kept. Ollama, inside the app, sends its calls the same way
//! without the socket (`in_app`).
//!
//! When the app isn't running (no socket, or one nobody answers), the
//! call is applied to the library on disk (`mcp::direct`), under an
//! exclusive lock that the app waits for at launch
//! (`hold_app_lock_waiting`).

use crate::app::Workspace;
use gpui::{Context, Window};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

pub const SOCKET: &str = "mcp.sock";
pub const TOKEN: &str = "mcp.token";
/// A call's line, at most: a long note's Markdown, or a drawing.
const MAX_CALL: u64 = 8 << 20;
/// A reply's line, at most: up to six pictures (`view_image`), base64.
const MAX_REPLY: u64 = 64 << 20;
/// How long a call may take in the app.
const REPLY_WAIT: Duration = Duration::from_secs(60);
/// A connection that says nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(10);
/// The direct path can't run: the app holds the lock but isn't
/// answering yet.
pub const STARTING: &str = "The app is starting; try again in a moment.";

/// A tool call for the app's main thread, and where its reply goes.
pub struct Call {
    pub tool: String,
    pub args: Value,
    pub reply: mpsc::Sender<Result<Vec<Value>, String>>,
    /// How many times the AI had been stopped when it was sent: one sent
    /// before the last stop isn't applied (`route_call`).
    pub stops: u64,
    /// The panel's chat turn or the Live session it's part of; none from
    /// Neovim or anything else outside the app's own runs. Its journal
    /// entry carries it, and once that turn is stopped it isn't applied
    /// (`stop_turn`).
    pub turn: Option<u64>,
}

impl Call {
    /// A call made on this thread, for the turn this thread works for
    /// (`ai_journal::caller_turn`).
    pub fn new(tool: impl Into<String>, args: Value, reply: mpsc::Sender<Result<Vec<Value>, String>>) -> Call {
        Call { tool: tool.into(), args, reply, stops: stops(), turn: crate::ai_journal::caller_turn() }
    }
}

/// The variable a panel turn's `claude` gets (Live's: its session's
/// number), which its MCP server (this binary, `--mcp-server`) passes on
/// with each call.
pub const TURN_ENV: &str = "LSKILLS_TURN";

/// The variable beside it: which run of the app started that `claude`
/// (`run_id`). The server passes it on too.
pub const RUN_ENV: &str = "LSKILLS_RUN";

/// This run of the app, as a random word: a call that names a turn must
/// name this run too (`serve`). A `claude` left over from an earlier run
/// (a crash, a force quit) can read the new app's token, and its turn
/// number may be given out again here; its run never is.
pub(crate) fn run_id() -> &'static str {
    static RUN: OnceLock<String> = OnceLock::new();
    RUN.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

/// `cmd` (a `claude`) is started for turn `turn` of this run: its tool
/// server says so with each call.
pub(crate) fn for_turn(cmd: &mut std::process::Command, turn: u64) {
    cmd.env(TURN_ENV, turn.to_string()).env(RUN_ENV, run_id());
}

/// The answer to a call of a turn that isn't this run's.
pub const EARLIER_RUN: &str = "This call is from an earlier run of the app; nothing was changed.";
/// The answer when the app that started this tool server has gone.
pub const APP_GONE: &str = "The app has quit; nothing was changed.";

/// A turn id as the variable or a call line has it: a number, or none.
pub(crate) fn turn_of(v: Option<&str>) -> Option<u64> {
    v.and_then(|s| s.trim().parse::<u64>().ok()).filter(|&t| t != 0)
}

/// How many times the AI has been stopped (`stop_calls`).
static STOPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn stops() -> u64 {
    STOPS.load(std::sync::atomic::Ordering::SeqCst)
}

/// The answer to a call that was waiting when the AI was stopped.
pub const STOPPED: &str = "Stopped by you; nothing was changed.";

/// The AI stopped: every call sent until now and not yet applied is
/// answered `STOPPED`, not applied.
pub fn stop_calls() {
    STOPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// The turns and Live sessions stopped in this run of the app. One
/// number for each, kept until the app quits: a stop is a person's key
/// press, so even thousands of them are a few kilobytes.
static STOPPED_TURNS: Mutex<std::collections::BTreeSet<u64>> = Mutex::new(std::collections::BTreeSet::new());

/// Turn `turn` was stopped (or its Live session ended): every call that
/// carries its number from now on is answered `STOPPED`, not applied,
/// reads too, whenever it arrives (`route_call`). A `claude` that outlives
/// its SIGTERM, its tool server working off what it was sent, or another
/// provider's thread that hasn't seen the stop yet, changes nothing more.
/// The next turn has a number of its own (`ai_journal::new_turn`).
pub(crate) fn stop_turn(turn: u64) {
    if turn != 0 {
        STOPPED_TURNS.lock().unwrap_or_else(|e| e.into_inner()).insert(turn);
        // A question of its still open is closed, kept: a yes to it would
        // change nothing any more (`ai_ask::settle`).
        crate::ai_ask::close_for_turn(turn);
    }
}

/// Whether `turn` was stopped (`stop_turn`).
pub(crate) fn turn_stopped(turn: u64) -> bool {
    STOPPED_TURNS.lock().unwrap_or_else(|e| e.into_inner()).contains(&turn)
}

/// Tests set the turn counter back (`ai_journal::as_at_launch`): a number
/// given out again there isn't the stopped turn's.
#[cfg(test)]
pub(crate) fn forget_stopped(turn: u64) {
    STOPPED_TURNS.lock().unwrap_or_else(|e| e.into_inner()).remove(&turn);
}

/// The listening socket. Dropped (the app quitting): the socket and the
/// token are removed.
pub struct Bridge {
    dir: PathBuf,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(socket_path(&self.dir));
        let _ = std::fs::remove_file(self.dir.join(TOKEN));
    }
}

/// A socket's path is at most 104 bytes on macOS. The socket goes in the
/// app's folder when that fits (it does for any usual home folder);
/// otherwise in this user's own temporary folder, named after the app's
/// folder, so both sides find the same one.
fn socket_path(dir: &Path) -> PathBuf {
    let p = dir.join(SOCKET);
    if p.as_os_str().len() < 100 {
        return p;
    }
    // FNV-1a: the same in every build.
    let h = dir.as_os_str().as_encoded_bytes().iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    std::env::temp_dir().join(format!("lskills-{h:016x}.sock"))
}

impl Bridge {
    /// Listen in `dir`; each call that passes the checks goes to `tx`. A
    /// socket file left by an app that crashed is replaced; one that
    /// answers belongs to a running app and is left alone (an error).
    pub fn start(dir: &Path, tx: async_channel::Sender<Call>) -> std::io::Result<Bridge> {
        std::fs::create_dir_all(dir)?;
        let sock = socket_path(dir);
        if sock.exists() {
            if UnixStream::connect(&sock).is_ok() {
                return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another app is answering on the socket"));
            }
            std::fs::remove_file(&sock)?;
        }
        let tok = dir.join(TOKEN);
        let _ = std::fs::remove_file(&tok);
        let listener = bind_private(&sock)?;
        // From here on, a failure removes the socket and the token.
        let bridge = Bridge { dir: dir.to_path_buf() };
        let token = new_token();
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tok)?.write_all(token.as_bytes())?;
        std::thread::Builder::new().name("mcp-bridge".into()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (tx, token) = (tx.clone(), token.clone());
                let _ = std::thread::Builder::new().name("mcp-call".into()).spawn(move || serve(stream, &token, &tx));
            }
        })?;
        Ok(bridge)
    }
}

/// A socket at `sock` that only this user can reach from the start:
/// bound in a new 0700 folder, made 0600, then moved into place.
fn bind_private(sock: &Path) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::DirBuilderExt;
    let parent = sock.parent().unwrap_or(Path::new("."));
    let tmp = parent.join(format!(".lskills-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]));
    std::fs::DirBuilder::new().mode(0o700).create(&tmp)?;
    let inner = tmp.join("s");
    let bound = UnixListener::bind(&inner).and_then(|l| {
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&inner, sock)?;
        Ok(l)
    });
    let _ = std::fs::remove_file(&inner);
    let _ = std::fs::remove_dir(&tmp);
    bound
}

/// 32 random bytes, as hex (two v4 UUIDs: the OS's random source).
fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// `a == b` in a time that doesn't depend on where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// One line of at most `max` bytes (without its newline); `None` at the
/// end, on an error, or past `max`.
fn read_line(r: &mut impl BufRead, max: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let n = r.by_ref().take(max + 1).read_until(b'\n', &mut buf).ok()?;
    if n == 0 || buf.len() as u64 > max && buf.last() != Some(&b'\n') {
        return None;
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    Some(buf)
}

/// A call from the socket, checked: the tool is one we have, `args` an
/// object (none: `{}`).
fn parse_call(line: &[u8]) -> Result<(String, Value), String> {
    let v: Value = serde_json::from_slice(line).map_err(|_| "the call isn't JSON".to_string())?;
    let tool = v["tool"].as_str().ok_or("the call names no tool")?;
    if !crate::mcp::TOOLS.contains(&tool) && tool != crate::web_pages::TOOL {
        return Err(format!("unknown tool: {tool}"));
    }
    let args = match v.get("args") {
        None | Some(Value::Null) => json!({}),
        Some(a @ Value::Object(_)) => a.clone(),
        Some(_) => return Err("the tool's arguments must be an object".into()),
    };
    Ok((tool.to_string(), args))
}

/// One connection: the token, then one call, then its reply.
fn serve(stream: UnixStream, token: &str, tx: &async_channel::Sender<Call>) {
    let _ = stream.set_read_timeout(Some(IDLE));
    let _ = stream.set_write_timeout(Some(IDLE));
    let Ok(mut out) = stream.try_clone() else { return };
    let mut r = BufReader::new(stream);
    let answer = |out: &mut UnixStream, res: Result<Vec<Value>, String>| {
        let v = match res {
            Ok(parts) => json!({ "ok": parts }),
            Err(e) => json!({ "err": e }),
        };
        let _ = writeln!(out, "{v}");
    };
    let authed = read_line(&mut r, 1024)
        .and_then(|l| serde_json::from_slice::<Value>(&l).ok())
        .and_then(|v| v["token"].as_str().map(|t| same(t.as_bytes(), token.as_bytes())))
        .unwrap_or(false);
    if !authed {
        answer(&mut out, Err("not allowed".into()));
        return;
    }
    let Some(line) = read_line(&mut r, MAX_CALL) else {
        answer(&mut out, Err("the call is too long or cut off; nothing was changed".into()));
        return;
    };
    // The turn the caller says it's part of: which "Undo this turn" its
    // change belongs to, and, once that turn is stopped, that it's refused
    // (`stop_turn`). Never anything it may do that another call may not.
    let said = serde_json::from_slice::<Value>(&line).ok();
    let turn = said.as_ref().and_then(|v| v["turn"].as_u64()).filter(|&t| t != 0);
    // A turn's call names this run of the app; one that names another, or
    // none (an older tool server's line), is an earlier run's.
    if turn.is_some() && said.as_ref().and_then(|v| v["run"].as_str()) != Some(run_id()) {
        answer(&mut out, Err(EARLIER_RUN.into()));
        return;
    }
    crate::ai_journal::set_caller_turn(turn);
    let res = parse_call(&line).and_then(|(tool, args)| ask(tx, tool, args));
    answer(&mut out, res);
}

/// The call applied by whoever reads `tx` (the app's main thread), and
/// its reply.
fn ask(tx: &async_channel::Sender<Call>, tool: String, args: Value) -> Result<Vec<Value>, String> {
    // Here, on the caller's thread: the app's main thread never waits for
    // the SVG helper.
    crate::mcp::svg_taken(&tool, &args)?;
    let (reply, rx) = mpsc::channel();
    tx.send_blocking(Call::new(tool, args, reply)).map_err(|_| "the app is closing; nothing was changed".to_string())?;
    let parts = rx.recv_timeout(REPLY_WAIT).map_err(|_| "the app didn't answer in time".to_string())??;
    // Its SVGs drawn here too, after the app has answered (2c).
    Ok(crate::mcp::draw_svgs(parts))
}

/// What the running app said, or that no app answered.
#[derive(Debug)]
pub enum Forward {
    Answered(Result<Vec<Value>, String>),
    NoApp,
}

/// Send one call to the app listening in `dir`. `NoApp` only when the
/// call can't have reached it (no token, no socket, nobody listening);
/// a failure after that is an error, never applied a second time here.
pub fn forward(dir: &Path, tool: &str, args: &Value) -> Forward {
    forward_as(dir, tool, args, turn_of(std::env::var(TURN_ENV).ok().as_deref()), std::env::var(RUN_ENV).ok().as_deref())
}

/// `forward`, for turn `turn` of this run of the app (none: not a turn's
/// call).
#[cfg(test)]
pub(crate) fn forward_for(dir: &Path, tool: &str, args: &Value, turn: Option<u64>) -> Forward {
    forward_as(dir, tool, args, turn, Some(run_id()))
}

/// `forward`, for turn `turn` of the app's run `run`, as the tool server
/// was told them when its `claude` was started.
pub(crate) fn forward_as(dir: &Path, tool: &str, args: &Value, turn: Option<u64>, run: Option<&str>) -> Forward {
    let Ok(token) = std::fs::read_to_string(dir.join(TOKEN)) else { return Forward::NoApp };
    let Ok(mut s) = UnixStream::connect(socket_path(dir)) else { return Forward::NoApp };
    let _ = s.set_write_timeout(Some(IDLE));
    let _ = s.set_read_timeout(Some(REPLY_WAIT + Duration::from_secs(5)));
    if writeln!(s, "{}", json!({ "token": token.trim() })).is_err() {
        return Forward::NoApp;
    }
    // Refused before it was all sent (a wrong token, too long): the
    // app's answer says why.
    let _ = writeln!(s, "{}", json!({ "tool": tool, "args": args, "turn": turn, "run": run }));
    let mut r = BufReader::new(s);
    let res = read_line(&mut r, MAX_REPLY)
        .and_then(|l| serde_json::from_slice::<Value>(&l).ok())
        .map(|v| match (v.get("ok"), v["err"].as_str()) {
            (Some(Value::Array(parts)), _) => Ok(parts.clone()),
            (_, Some(e)) => Err(e.to_string()),
            _ => Err("the app's answer couldn't be read".into()),
        })
        .unwrap_or_else(|| Err("the app didn't answer; the call may or may not have been applied".into()));
    Forward::Answered(res)
}

/// The app's folder: where the library, the socket and the token are.
fn app_dir() -> PathBuf {
    crate::persistence::db_path().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// A `tools/call` from `--mcp-server`: to the running app, or applied
/// here when there's none.
pub fn route(tool: &str, args: &Value) -> Result<Vec<Value>, String> {
    let of_a_turn = std::env::var_os(TURN_ENV).is_some();
    route_from(forward(&app_dir(), tool, args), of_a_turn, || crate::mcp::direct(tool, args))
}

/// What `route` answers. With no app: a tool server that an app's turn
/// started (`of_a_turn`) refuses, as that app has gone, and with it the
/// person's Stop; what its `claude` had still sent changes nothing. Any
/// other (Neovim's, the person's own terminal) applies the call itself
/// (`direct`).
pub(crate) fn route_from(forwarded: Forward, of_a_turn: bool, direct: impl FnOnce() -> Result<Vec<Value>, String>) -> Result<Vec<Value>, String> {
    match forwarded {
        Forward::Answered(r) => r,
        Forward::NoApp if of_a_turn => Err(APP_GONE.into()),
        Forward::NoApp => direct(),
    }
}

/// The app's own channel, for calls made inside it (Ollama).
static IN_APP: OnceLock<async_channel::Sender<Call>> = OnceLock::new();
/// The app's socket, removed when the app quits.
static LISTENING: Mutex<Option<Bridge>> = Mutex::new(None);

/// Inside the app, off its main thread: the call applied by the app.
/// `None` outside the app.
pub fn in_app(tool: &str, args: &Value) -> Option<Result<Vec<Value>, String>> {
    let tx = IN_APP.get()?;
    Some(parse_call(json!({ "tool": tool, "args": args }).to_string().as_bytes()).and_then(|(t, a)| ask(tx, t, a)))
}

/// How a call is checked now: while a question is open, changes wait
/// and reads go ahead.
pub(crate) fn asked_now() -> crate::mcp::Asked {
    if crate::ai_ask::asking() { crate::mcp::Asked::Busy } else { crate::mcp::Asked::No }
}

/// A checked call's result to its caller (the socket's, or Ollama's
/// `in_app`); one that needs a yes is parked with its reply instead,
/// for the card or the time-out to answer: its question's id.
pub(crate) fn deliver(call: Call, res: Result<crate::mcp::Outcome, String>) -> Option<u64> {
    match res {
        Ok(crate::mcp::Outcome::Done(parts)) => drop(call.reply.send(Ok(parts))),
        Err(e) => drop(call.reply.send(Err(e))),
        Ok(crate::mcp::Outcome::Ask(q)) => return crate::ai_ask::park(&call.tool, call.args.clone(), q, call.reply),
    }
    None
}

/// The database's lock taken exclusively, if no one holds it (the
/// direct path, while it reads and writes).
pub fn exclusive_lock(db: &Path) -> Option<std::fs::File> {
    if let Some(dir) = db.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(crate::persistence::lock_path(db)).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

/// The app's shared lock (`persistence::hold_app_lock`), waiting up to
/// `wait` for a direct call to finish.
pub fn hold_app_lock_waiting(db: &Path, wait: Duration) -> Option<std::fs::File> {
    let until = std::time::Instant::now() + wait;
    loop {
        if let Some(f) = crate::persistence::hold_app_lock(db) {
            return Some(f);
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The calls from `rx`, one at a time, for as long as the app runs:
/// on the app, not on a window, so closing the one that started it
/// leaves the AI's tools working.
pub(crate) fn serve_calls(rx: async_channel::Receiver<Call>, cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        while let Ok(call) = rx.recv().await {
            let parked = cx.update(|cx| route_call(call, cx));
            if let Some(id) = parked {
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(crate::ai_ask::ANSWER_WAIT).await;
                    crate::ai_ask::time_out(id);
                })
                .detach();
            }
        }
    })
    .detach();
}

/// The window a call acts in: the active one; with the app in the
/// background, the one active last; if that's gone, any open one.
pub(crate) fn call_window(cx: &gpui::App) -> Option<gpui::WindowHandle<Workspace>> {
    let workspaces: Vec<gpui::WindowHandle<Workspace>> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()).collect();
    let is_open = |h: gpui::AnyWindowHandle| workspaces.iter().find(|w| gpui::AnyWindowHandle::from(**w) == h).copied();
    cx.active_window()
        .and_then(is_open)
        .or_else(|| crate::shared::get(cx).and_then(|s| s.read(cx).last_active).and_then(is_open))
        .or_else(|| workspaces.first().copied())
}

/// One call applied in `call_window`, its answer sent (or the call
/// parked for the user's yes: its question's id).
pub(crate) fn route_call(call: Call, cx: &mut gpui::App) -> Option<u64> {
    // On the main thread: how long the window waits for this call.
    let _t = crate::timing::span(format!("app.main_thread_call {}", call.tool));
    // Sent before the last stop, or part of a stopped turn whenever it was
    // sent: not applied, and nothing is read, asked or opened for it.
    if call.stops < stops() || call.turn.is_some_and(turn_stopped) {
        let _ = call.reply.send(Err(STOPPED.into()));
        return None;
    }
    // Its entries carry its turn, and a question parked keeps it.
    let _turn = crate::ai_journal::Applying::new(call.turn);
    // Claude Code asks whether a page may be opened: the chat answers.
    if call.tool == crate::web_pages::TOOL {
        use crate::web_pages::Verdict;
        let window = call_window(cx);
        let res = match crate::shared::get(cx).map(|sh| sh.read(cx).chat.read(cx).may_call(&call.args)) {
            Some(Verdict::Say(parts)) => Ok(parts),
            Some(Verdict::Ask(q, args)) if let Some(w) = window => {
                let parked = crate::ai_ask::park(&call.tool, args, q, call.reply);
                if parked.is_some() {
                    let _ = w.update(cx, |ws, _, cx| ws.question_came(cx));
                }
                return parked;
            }
            Some(Verdict::Ask(..)) => Err("no window of the app is open to ask the user in".into()),
            None => Err("the app is starting".into()),
        };
        let _ = call.reply.send(res);
        return None;
    }
    // A file he handed over: looked up here, read off the main thread.
    if call.tool == crate::attachments::TOOL {
        read_file(call, cx);
        return None;
    }
    let Some(handle) = call_window(cx) else {
        let _ = call.reply.send(Err("no window of the app is open; open one and try again. Nothing was changed.".into()));
        return None;
    };
    let asked = asked_now();
    // The line above the composer, while the panel's reply runs.
    let _ = handle.update(cx, |ws, _, cx| {
        if ws.chat.read(cx).agent_streaming {
            let access = crate::ai_lock::access().ok();
            let a = crate::chat::Activity::for_call(&call.tool, &call.args, ws.lib(cx), access.as_ref());
            let step = crate::live_steps::for_call(&call.tool, &call.args, &a);
            ws.chat.update(cx, |c, cx| {
                if c.label_step(step) {
                    c.activity = a;
                }
                cx.notify();
            });
        }
    });
    let journaled = crate::ai_journal::journal().entries.last().map(|e| e.id);
    let res = handle
        .update(cx, |ws, window, cx| ws.apply_call(&call.tool, &call.args, asked, window, cx))
        .unwrap_or_else(|_| Err("the app is closing; nothing was changed".into()));
    // An edit's journal entry: its step's Undo (`live_steps`).
    if let Some(id) = crate::ai_journal::journal().entries.last().map(|e| e.id).filter(|&id| Some(id) != journaled) {
        let _ = handle.update(cx, |ws, _, cx| {
            if ws.chat.read(cx).agent_streaming {
                ws.chat.update(cx, |c, _| c.step_journal(id));
            }
        });
    }
    // One that didn't work: its step says so (`live_steps::Why`).
    if let Err(e) = &res {
        let why = crate::live_steps::Why::of_error(e);
        let _ = handle.update(cx, |ws, _, cx| {
            if ws.chat.read(cx).agent_streaming {
                ws.chat.update(cx, |c, _| c.step_didnt_work(why));
            }
        });
    }
    let parked = deliver(call, res);
    if parked.is_some() {
        let _ = handle.update(cx, |ws, _, cx| ws.question_came(cx));
    }
    parked
}

/// `read_attachment`: checked against the open chat's files here, on the
/// main thread, then read on a thread of its own, so a big file never
/// holds the window. A note's lock that can't be read counts as locked.
fn read_file(call: Call, cx: &mut gpui::App) {
    let Some(shared) = crate::shared::get(cx) else {
        let _ = call.reply.send(Err("the app is starting".into()));
        return;
    };
    let access = crate::ai_lock::access().ok();
    let locked = |id| access.as_ref().is_none_or(|a| a.is_locked(id));
    let chat = shared.read(cx).chat.clone();
    let ask = crate::attachments::lookup(chat.read(cx).attachments.as_ref(), &call.args, &locked);
    let ask = match ask {
        Ok(a) => a,
        Err(e) => {
            let _ = call.reply.send(Err(e));
            return;
        }
    };
    chat.update(cx, |c, cx| {
        if c.agent_streaming {
            let a = crate::chat::Activity::Reading(Some(ask.file.name.clone()));
            if c.label_step(crate::live_steps::for_call(&call.tool, &call.args, &a)) {
                c.activity = a;
            }
            cx.notify();
        }
    });
    let (reply, sent, turn) = (call.reply, call.stops, call.turn);
    std::thread::spawn(move || {
        let _ = reply.send(unless_stopped(sent, turn, crate::attachments::read(&ask)));
    });
}

/// What a call that took a while off the main thread answers: `done`,
/// unless the AI was stopped meanwhile (the call sent when `sent` stops
/// had been, for turn `turn`). A file read then isn't handed over.
pub(crate) fn unless_stopped(sent: u64, turn: Option<u64>, done: Result<Vec<Value>, String>) -> Result<Vec<Value>, String> {
    if sent < stops() || turn.is_some_and(turn_stopped) {
        return Err(STOPPED.into());
    }
    done
}

impl Workspace {
    /// At launch: the socket and the in-app channel; their calls applied
    /// on the main thread, one at a time, each in the window it's for
    /// (`route_call`).
    pub(crate) fn start_mcp_bridge(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<Call>();
        if IN_APP.set(tx.clone()).is_err() {
            return; // started already: one loop for the app (`serve_calls`)
        }
        match Bridge::start(&app_dir(), tx) {
            Ok(b) => *LISTENING.lock().unwrap_or_else(|e| e.into_inner()) = Some(b),
            Err(e) => eprintln!("learning-skills-app: the AI's tools can't reach the app: {e}"),
        }
        cx.on_app_quit(|_, _| {
            LISTENING.lock().unwrap_or_else(|e| e.into_inner()).take();
            async {}
        })
        .detach();
        serve_calls(rx, cx);
    }

    /// A tool call in this window: the ones about what it shows
    /// (`get_context`, `run_command`) here, the note tools on the library.
    pub(crate) fn apply_call(&mut self, tool: &str, args: &Value, asked: crate::mcp::Asked, window: &mut Window, cx: &mut Context<Self>) -> Result<crate::mcp::Outcome, String> {
        let res = self.apply_call_here(tool, args, asked, window, cx);
        // A refusal is in the activity list (a wrong argument isn't).
        if let Err(e) = &res
            && let Some(line) = crate::mcp::refusal_line(e)
        {
            crate::ai_journal::keep(crate::ai_journal::Entry::note(line), true);
            cx.refresh_windows();
        }
        res
    }

    fn apply_call_here(&mut self, tool: &str, args: &Value, asked: crate::mcp::Asked, window: &mut Window, cx: &mut Context<Self>) -> Result<crate::mcp::Outcome, String> {
        if !crate::mcp::WINDOW_TOOLS.contains(&tool) {
            return self.apply_tool_call(tool, args, asked, cx);
        }
        if self.library_error.is_some() {
            return Err("the library couldn't be opened; nothing was changed".into());
        }
        let access = crate::ai_lock::access()?;
        if tool == "get_context" {
            let c = self.with_ai_view(cx, |lib, view| crate::ai_context::context(lib, &access, view));
            return Ok(crate::mcp::Outcome::Done(vec![json!({ "type": "text", "text": serde_json::to_string_pretty(&c).unwrap_or_default() })]));
        }
        // `run_command`: its command's effect, checked as any change is.
        // An edit where you are changes the open note: a hands-off or
        // locked one refuses it.
        let shown = self.save_before_ai(cx);
        let mut plan = crate::mcp::plan(self.lib(cx), &access, tool, args)?;
        if crate::app::commands::EDITS_HERE.contains(&args["id"].as_str().unwrap_or_default()) {
            let cur = self.current.ok_or("no note is open; nothing was changed")?;
            plan.notes.push(cur);
            if access.visible(cur) {
                let t = learning_skills_core::links::shown_title(&self.lib(cx).get(cur).map(|d| d.title.text.clone()).unwrap_or_default());
                plan.question = format!("Let the assistant change \u{201C}{t}\u{201D} where your cursor is?");
            }
        }
        if let Some(q) = crate::mcp::allowed(self.lib(cx), &access, &plan, asked)? {
            return Ok(crate::mcp::Outcome::Ask(q));
        }
        let changes = plan.effect == learning_skills_core::ai_access::Effect::Edit;
        let snap = changes.then(|| crate::ai_journal::Snapshot::take(self.lib(cx), &plan.notes));
        let id = args["id"].as_str().unwrap_or_default();
        // Whatever it runs, your focus stays where it was (opening a note
        // or a tab would put it in the editor).
        let focused = window.focused(cx);
        let said = self.run_command(id, args.get("args").unwrap_or(&Value::Null), crate::app::commands::By::Ai, window, cx);
        match &focused {
            Some(f) => window.focus(f, cx),
            None => window.blur(cx),
        }
        // A rename, in every view of its note (`show_ai_edits`). An edit
        // where you are is the editor's own: its save took it to them.
        if !crate::app::commands::EDITS_HERE.contains(&id) {
            self.show_ai_edits(shown, cx);
        }
        let said = said?;
        if let Some(e) = snap.and_then(|s| s.entry(self.lib(cx))) {
            // Saved now, so the Undo kept in `ai-undo.db` is for a change
            // that landed.
            let mut saved = Ok(());
            self.shared.update(cx, |s, _| crate::persistence::with_conn(|c| saved = crate::persistence::save_changes_in(c, &mut s.library, crate::persistence::now())));
            self.record_ai_change(e, saved.is_ok(), cx);
        }
        cx.notify();
        Ok(crate::mcp::Outcome::Done(vec![json!({ "type": "text", "text": said })]))
    }

    /// The open note as the AI left it, as one undo step in the editor;
    /// the library has it already.
    pub(crate) fn show_ai_edit(&mut self, doc: learning_skills_core::Document, cx: &mut Context<Self>) {
        let backlinks = crate::app::shown_backlinks(self.lib(cx), self.current);
        self.editor.update(cx, |ed, cx| {
            ed.set_doc_as_edit(doc, cx);
            ed.backlinks = backlinks;
        });
        self.synced_rev = self.editor.read(cx).core.revision();
    }

    /// This window as `get_context` sees it, handed to `f`.
    fn with_ai_view<T>(&self, cx: &gpui::App, f: impl FnOnce(&learning_skills_core::Library, &crate::ai_context::View) -> T) -> T {
        let tabs: Vec<_> = self.tabs.tabs().iter().map(|t| t.id).collect();
        let sidebar = self.sidebar_open.then(|| self.sidebar_tab.to_meta());
        let ed = self.editor.read(cx);
        let view = crate::ai_context::View {
            current: self.current,
            core: &ed.core,
            tabs,
            active_tab: self.tabs.active(),
            sidebar,
            subtree: self.subtree_open,
            agent: self.agent_open,
        };
        f(self.lib(cx), &view)
    }

    /// What's on screen in this window, short, for the prompt of a
    /// message sent from it (`ai_context::on_screen`). `None` when the
    /// library or the AI settings can't be read.
    pub(crate) fn on_screen(&self, cx: &gpui::App) -> Option<String> {
        if self.library_error.is_some() {
            return None;
        }
        let access = crate::ai_lock::access().ok()?;
        Some(self.with_ai_view(cx, |lib, view| crate::ai_context::on_screen(lib, &access, view)))
    }

    /// An action of the AI's into the journal (and so the activity list),
    /// and the blocks it changed in the open note tinted for a moment.
    /// Kept in `ai-undo.db` too when the change was `saved`.
    pub(crate) fn record_ai_change(&mut self, e: crate::ai_journal::Entry, saved: bool, cx: &mut Context<Self>) {
        if let Some(cur) = self.current {
            let ids = e.changed_blocks(cur);
            if !ids.is_empty() {
                self.editor.update(cx, |ed, cx| ed.tint_blocks(ids, crate::editor::wikilink::AI_TINT, cx));
            }
        }
        crate::ai_journal::keep(e, saved);
        cx.refresh_windows();
    }

    /// Undo the AI's newest action not undone yet (the panel's Undo).
    pub(crate) fn undo_ai_action(&mut self, cx: &mut Context<Self>) -> Option<crate::ai_journal::Undone> {
        self.save_current(cx);
        let id = crate::ai_journal::journal().newest_to_undo(self.lib(cx))?;
        self.undo_ai_entry(id, cx)
    }

    /// "Undo this turn": every step of chat turn `turn` not undone yet,
    /// newest first, each as `undo_ai_entry` (merged with what changed
    /// since). How many were undone; none is not an error.
    pub(crate) fn undo_ai_turn(&mut self, turn: u64, cx: &mut Context<Self>) -> usize {
        self.save_current(cx);
        let ids = crate::ai_journal::journal().turn_to_undo(turn, self.lib(cx));
        ids.into_iter().filter(|&id| self.undo_ai_entry(id, cx).is_some()).count()
    }

    /// A fold's Undo All: `ids` (newest first), each as its own Undo
    /// would (`undo_ai_entry`). It stops at one that can't be undone, or
    /// whose undo couldn't put everything back (its `outcome` says why);
    /// the older ones stay as they are. How many it undid.
    pub(crate) fn undo_ai_entries(&mut self, ids: &[u64], cx: &mut Context<Self>) -> usize {
        let mut n = 0;
        for &id in ids {
            let Some(undone) = self.undo_ai_entry(id, cx) else { break };
            n += 1;
            if crate::ai_journal::undo_line(self.lib(cx), &undone).is_some() {
                break;
            }
        }
        n
    }

    /// Undo action `id` (the activity list's Undo): a normal local edit,
    /// merged with what changed since, so what came after it is kept.
    /// What it did, or `None` when there's nothing to undo.
    pub(crate) fn undo_ai_entry(&mut self, id: u64, cx: &mut Context<Self>) -> Option<crate::ai_journal::Undone> {
        let shown = self.save_before_ai(cx);
        let e = crate::ai_journal::journal().take_to_undo(id, self.lib(cx))?;
        let (undone, saved) = self.shared.update(cx, |s, cx| {
            cx.notify();
            let undone = crate::ai_journal::undo_in(&mut s.library, &e);
            let mut saved = Ok(());
            crate::persistence::with_conn(|conn| saved = crate::persistence::save_changes_in(conn, &mut s.library, crate::persistence::now()));
            (undone, saved)
        });
        if let Err(e) = saved {
            eprintln!("learning-skills-app: the undo couldn't be saved: {e}");
        }
        let line = crate::ai_journal::undo_line(self.lib(cx), &undone);
        crate::ai_journal::journal().set_outcome(id, line);
        crate::ai_journal::keep_state(id);
        cx.refresh_windows();
        match self.current {
            Some(id) if undone.removed.contains(&id) => {
                self.current = self.lib(cx).roots().first().copied();
                let doc = self.current.and_then(|id| self.lib(cx).get(id).cloned()).unwrap_or_default();
                self.show_doc(self.current, doc, cx);
            }
            Some(id) if undone.restored.contains(&id) => {
                if let Some(doc) = self.lib(cx).get(id).cloned() {
                    self.show_ai_edit(doc, cx);
                }
            }
            _ => {}
        }
        // Every other view of a note it put back, as after the AI's edit.
        self.show_ai_edits(shown, cx);
        cx.notify();
        Some(undone)
    }

    /// A question was parked: the AI panel opens to show its card. Only
    /// that: no focus, no other note, no tab (the app may be behind).
    pub(crate) fn question_came(&mut self, cx: &mut Context<Self>) {
        self.agent_open = true;
        cx.notify();
    }

    /// One tool call on the app's library: what you typed first, then the
    /// call, then the app's own save. If it changed the open note, the
    /// note is shown again with the caret kept; if it deleted it, the
    /// first note is shown. A note it changed that's shown in another
    /// pane or window is shown again there too (`show_ai_edits`).
    ///
    /// Checked first (`mcp::apply_checked`): one that needs the user's yes
    /// comes back as `Outcome::Ask`, nothing done.
    pub(crate) fn apply_tool_call(&mut self, tool: &str, args: &Value, asked: crate::mcp::Asked, cx: &mut Context<Self>) -> Result<crate::mcp::Outcome, String> {
        if self.library_error.is_some() {
            return Err("the library couldn't be opened; nothing was changed".into());
        }
        let access = crate::ai_lock::access()?;
        // What was typed, in every pane and window, then the call.
        let shown = self.save_before_ai(cx);
        let cur = self.current;
        let before = cur.and_then(|id| self.lib(cx).get(id).cloned());
        let assets = crate::persistence::assets_dir();
        // The notes a change may touch, as they are: one undoable action
        // (`ai_journal`). A delete isn't undoable yet (owner: C).
        let plan = crate::mcp::plan(self.lib(cx), &access, tool, args).ok();
        let snap = plan
            .as_ref()
            .filter(|p| p.effect == learning_skills_core::ai_access::Effect::Edit)
            .map(|p| crate::ai_journal::Snapshot::take(self.lib(cx), &p.notes));
        // A delete with Deleted Notes off is for good, as yours is: the
        // AI's earlier edits of those notes leave the Undo list and
        // `ai-undo.db` (nothing could be undone from them). Their uids
        // are read now, before the cards go.
        let for_good: Option<Vec<(learning_skills_core::DocId, Option<String>)>> = plan
            .as_ref()
            .filter(|p| p.effect == learning_skills_core::ai_access::Effect::Delete && !crate::trash_ui::on())
            .map(|p| p.notes.iter().map(|&d| (d, crate::trash_ui::uid_of(d))).collect());
        let (out, saved) = self.shared.update(cx, |s, cx| { cx.notify();
            let out = crate::mcp::apply_checked(&mut s.library, &crate::mcp::Ctx { assets: &assets, web_ok: crate::mcp::web_ok() }, &access, tool, args, asked);
            // Through the app's save, so a failure is said to him too.
            let saved = crate::persistence::save_changes_result(&mut s.library);
            (out, saved)
        });
        let entry = snap.and_then(|s| s.entry(self.lib(cx)));
        let after = cur.and_then(|id| self.lib(cx).get(id).cloned());
        match (cur, after) {
            // The open note: the AI's edit is one step in the editor's
            // undo, so ⌘Z takes it back (it used to wipe the undo).
            (Some(_), Some(doc)) if Some(&doc) != before.as_ref() => self.show_ai_edit(doc, cx),
            (Some(_), None) => {
                self.current = self.lib(cx).roots().first().copied();
                let doc = self.current.and_then(|id| self.lib(cx).get(id).cloned()).unwrap_or_default();
                self.show_doc(self.current, doc, cx);
            }
            _ => {}
        }
        // Every other view of a note it changed: another pane, a pane not
        // focused, another window. One left with the old text would save
        // it over the AI's words at the next key.
        self.show_ai_edits(shown, cx);
        // After the note is shown again, so the tint is on its blocks.
        if let Some(e) = entry {
            self.record_ai_change(e, saved.is_ok(), cx);
        }
        // Only the notes that did go, and only once that's saved.
        if let Some(notes) = for_good.filter(|_| saved.is_ok()) {
            let gone: Vec<(learning_skills_core::DocId, Option<String>)> = notes.into_iter().filter(|(d, _)| !self.lib(cx).contains(*d)).collect();
            if !gone.is_empty() {
                let ids: Vec<learning_skills_core::DocId> = gone.iter().map(|(d, _)| *d).collect();
                let uids: Vec<String> = gone.into_iter().filter_map(|(_, u)| u).collect();
                crate::ai_journal::forget_for_good(&uids, &ids);
            }
        }
        cx.notify();
        saved.map_err(|e| format!("the change couldn't be saved: {e}"))?;
        out
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "turn_apply_tests.rs"]
mod turn_apply_tests;

#[cfg(test)]
#[path = "svg_intake_tests.rs"]
mod svg_intake_tests;

#[cfg(test)]
#[path = "block_edit_tests.rs"]
mod block_edit_tests;

#[cfg(test)]
#[path = "title_once_tests.rs"]
mod title_once_tests;

#[cfg(test)]
#[path = "svg_view_tests.rs"]
mod svg_view_tests;

#[cfg(test)]
#[path = "ai_edit_views_tests.rs"]
mod ai_edit_views_tests;
