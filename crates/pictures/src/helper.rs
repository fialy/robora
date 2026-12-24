//! SVGs are read and drawn in a process of their own (2c): a small,
//! purposely made SVG can crash `usvg` (circles of clip paths, masks or
//! patterns), keep a core busy or take gigabytes, and no limit inside the
//! app can stop that. So the program starts itself again with
//! [`HELPER_ARG`]; that copy reads SVGs from a pipe and answers with the
//! size or the pixels, and the app only ever sees an answer.
//!
//! - **The helper** ([`serve_if_helper`], the first thing `main` does):
//!   no library, settings, window, log or network; only the system fonts.
//!   It ends when its parent does.
//! - **The parent** ([`SvgHelper`]): starts it, gives each picture at most
//!   10 s and 1 GB (on macOS the parent looks at the helper's memory every
//!   50 ms and kills it; on Linux `setrlimit` too), checks every answer's
//!   lengths, starts a new one after a crash, and remembers a bad file by
//!   its SHA-256 until the app quits.
//!
//! Three answers, kept apart: the size or pixels; [`HelperError::Bad`]
//! (this file crashed it, took too long or too much memory, or has no
//! size); [`HelperError::Unavailable`] (the helper couldn't start: that
//! says nothing about the picture).
//!
//! The pipe, both ways, little-endian:
//! - hello, from the helper once started: `LSKSVG1\n`;
//! - request: `S` (size) or `R` (render), width `u32`, length `u32`, bytes;
//! - answer: `K` w h (size), `P` w h then w × h × 4 RGBA bytes (pixels),
//!   or `N` length message (the SVG's own refusal: it doesn't parse, or
//!   has no size).

use crate::svg;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The hidden argument that makes the program the helper.
pub const HELPER_ARG: &str = "--lskills-svg-helper";

const HELLO: &[u8; 8] = b"LSKSVG1\n";
/// The largest picture the helper draws, and the parent takes, each way.
pub const MAX_SIDE: u32 = 8192;
/// The longest refusal message taken from the helper.
const MAX_MESSAGE: u32 = 4096;

/// What a picture may take in the helper.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub time: Duration,
    pub memory: u64,
    /// How often the parent looks at the helper's memory.
    pub poll: Duration,
    /// How long a new helper has to say hello.
    pub start: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { time: Duration::from_secs(10), memory: 1 << 30, poll: Duration::from_millis(50), start: Duration::from_secs(5) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperError {
    /// This file is bad: it crashed the helper, took too long or too much
    /// memory, made it answer nonsense, or doesn't parse with a size.
    /// Remembered until the app quits.
    Bad(String),
    /// The helper couldn't start or be reached: try again later. Says
    /// nothing about the picture; never remembered.
    Unavailable(String),
}

impl std::fmt::Display for HelperError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HelperError::Bad(why) => write!(f, "not a picture the app can show ({why})"),
            HelperError::Unavailable(why) => write!(f, "the SVG helper isn't available ({why})"),
        }
    }
}

// ---- the helper's side ----

/// If this process was started as the helper, serve until the parent goes
/// and exit; otherwise return at once. Call it first in `main`, before
/// anything opens a file, a window or a log.
pub fn serve_if_helper() {
    if std::env::args_os().nth(1).is_some_and(|a| a == HELPER_ARG) {
        serve();
        std::process::exit(0);
    }
}

/// Serve requests on stdin and stdout until stdin closes or the parent
/// is gone.
pub fn serve() {
    limit_own_memory();
    watch_parent();
    let mut input = BufReader::new(io::stdin().lock());
    let mut output = BufWriter::new(io::stdout().lock());
    if output.write_all(HELLO).and_then(|_| output.flush()).is_err() {
        return;
    }
    while let Ok(Some((op, width, bytes))) = read_request(&mut input) {
        if answer(&mut output, op, width, &bytes).and_then(|_| output.flush()).is_err() {
            return;
        }
    }
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// One request; `None` once stdin closes between requests.
fn read_request(r: &mut impl Read) -> io::Result<Option<(u8, u32, Vec<u8>)>> {
    let mut op = [0u8; 1];
    if r.read(&mut op)? == 0 {
        return Ok(None);
    }
    let width = read_u32(r)?;
    let len = read_u32(r)?;
    if len as u64 > svg::MAX_SVG_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "request too long"));
    }
    let mut bytes = vec![0u8; len as usize];
    r.read_exact(&mut bytes)?;
    Ok(Some((op[0], width, bytes)))
}

fn answer(w: &mut impl Write, op: u8, width: u32, bytes: &[u8]) -> io::Result<()> {
    let refuse = |w: &mut dyn Write, why: &str| -> io::Result<()> {
        let why = &why.as_bytes()[..why.len().min(MAX_MESSAGE as usize)];
        w.write_all(b"N")?;
        w.write_all(&(why.len() as u32).to_le_bytes())?;
        w.write_all(why)
    };
    match op {
        b'S' => match svg::size(bytes) {
            Some((sw, sh)) => {
                w.write_all(b"K")?;
                w.write_all(&sw.to_le_bytes())?;
                w.write_all(&sh.to_le_bytes())
            }
            None => refuse(w, "it doesn't read as an SVG with a size"),
        },
        b'R' => match svg::render(bytes, width) {
            Ok(img) => {
                w.write_all(b"P")?;
                w.write_all(&img.width().to_le_bytes())?;
                w.write_all(&img.height().to_le_bytes())?;
                w.write_all(img.as_raw())
            }
            Err(e) => refuse(w, &e),
        },
        _ => refuse(w, "unknown request"),
    }
}

/// End when the parent does, even in the middle of a picture.
fn watch_parent() {
    #[cfg(unix)]
    {
        // SAFETY: getppid has no preconditions.
        let parent = unsafe { libc::getppid() };
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                std::process::exit(0);
            }
        });
    }
}

/// On Linux the kernel enforces the memory limit too (macOS ignores
/// RLIMIT_AS, so there only the parent's watch counts).
fn limit_own_memory() {
    #[cfg(target_os = "linux")]
    {
        let bytes = Limits::default().memory + (256 << 20);
        let r = libc::rlimit { rlim_cur: bytes, rlim_max: bytes };
        // SAFETY: a plain struct passed by pointer.
        unsafe { libc::setrlimit(libc::RLIMIT_AS, &r) };
    }
}

// ---- the parent's side ----

/// A helper's answer, as read off its pipe (checked by the reader).
enum Frame {
    Hello,
    Size(u32, u32),
    Pixels(u32, u32, Vec<u8>),
    Refused(String),
}

struct Running {
    child: Child,
    /// Requests, written by a thread of their own: a helper that stops
    /// reading holds up that thread, never the caller, whose wait (and
    /// the time limit) goes on.
    requests: Sender<Vec<u8>>,
    /// For each request, whether all of it was written.
    written: Receiver<bool>,
    frames: Receiver<Result<Frame, String>>,
}

impl Running {
    fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads frames off the helper's stdout and checks their lengths: a side
/// within `MAX_SIDE`, a message within `MAX_MESSAGE`, exactly the pixel
/// bytes that go with the size. Anything else ends it with an error.
fn read_frames(out: impl Read + Send + 'static) -> Receiver<Result<Frame, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(out);
        let mut hello = [0u8; 8];
        if r.read_exact(&mut hello).is_err() || &hello != HELLO {
            let _ = tx.send(Err("no hello".into()));
            return;
        }
        let _ = tx.send(Ok(Frame::Hello));
        loop {
            let frame = (|| -> Result<Frame, String> {
                let mut tag = [0u8; 1];
                r.read_exact(&mut tag).map_err(|_| CRASHED.to_string())?;
                let mut u = || read_u32(&mut r).map_err(|_| "it stopped halfway".to_string());
                match tag[0] {
                    b'K' | b'P' => {
                        let (w, h) = (u()?, u()?);
                        if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
                            return Err(format!("a size out of bounds ({w} × {h})"));
                        }
                        if tag[0] == b'K' {
                            return Ok(Frame::Size(w, h));
                        }
                        let mut px = vec![0u8; w as usize * h as usize * 4];
                        r.read_exact(&mut px).map_err(|_| "it stopped halfway".to_string())?;
                        Ok(Frame::Pixels(w, h, px))
                    }
                    b'N' => {
                        let n = u()?;
                        if n > MAX_MESSAGE {
                            return Err("a message too long".into());
                        }
                        let mut m = vec![0u8; n as usize];
                        r.read_exact(&mut m).map_err(|_| "it stopped halfway".to_string())?;
                        Ok(Frame::Refused(String::from_utf8_lossy(&m).into_owned()))
                    }
                    t => Err(format!("an answer it can't give ({t:#04x})")),
                }
            })();
            let end = frame.is_err();
            if tx.send(frame).is_err() || end {
                return;
            }
        }
    });
    rx
}

/// The helper's memory as the system counts it for the process (macOS:
/// its footprint, compressed pages included; Linux: resident pages).
fn memory_of(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is a rusage_info_v2, the flavour asked for.
        let r = unsafe { libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V2, &mut info as *mut _ as *mut libc::rusage_info_t) };
        (r == 0).then_some(info.ri_phys_footprint)
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let pages: u64 = s.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4096)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// The app's side: one helper, started when first needed and again after
/// a crash. Not `Sync`: callers keep it behind their own lock, and never
/// while holding the engine's, the library's or the hub's.
pub struct SvgHelper {
    program: PathBuf,
    args: Vec<OsString>,
    limits: Limits,
    running: Option<Running>,
    bad: HashMap<[u8; 32], String>,
    /// Files whose helper was stopped from outside, and when: a second
    /// time within `STOPPED_WINDOW` makes the file bad.
    stopped: HashMap<[u8; 32], Instant>,
    starts: usize,
    last_memory: u64,
}

impl SvgHelper {
    /// This program, started again as the helper.
    pub fn for_this_program() -> io::Result<SvgHelper> {
        Ok(SvgHelper::new(std::env::current_exe()?, vec![HELPER_ARG.into()], Limits::default()))
    }

    pub fn new(program: PathBuf, args: Vec<OsString>, limits: Limits) -> SvgHelper {
        SvgHelper { program, args, limits, running: None, bad: HashMap::new(), stopped: HashMap::new(), starts: 0, last_memory: 0 }
    }

    /// How many helpers were started (tests: a bad file isn't tried again).
    pub fn starts(&self) -> usize {
        self.starts
    }

    /// The running helper's process id.
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }

    /// The helper's memory when last looked at, in bytes (what a bad file
    /// had taken when it was stopped).
    pub fn last_memory(&self) -> u64 {
        self.last_memory
    }

    /// How many files are remembered as bad.
    pub fn bad_files(&self) -> usize {
        self.bad.len()
    }

    /// The natural size in points.
    pub fn size(&mut self, bytes: &[u8]) -> Result<(u32, u32), HelperError> {
        match self.ask(b'S', 0, bytes)? {
            Frame::Size(w, h) => Ok((w, h)),
            _ => Err(self.nonsense(bytes)),
        }
    }

    /// Drawn `width` pixels wide (clamped to 1..=8192), RGBA, not
    /// premultiplied, as `svg::render`.
    pub fn render(&mut self, bytes: &[u8], width: u32) -> Result<image::RgbaImage, HelperError> {
        let want = width.clamp(1, MAX_SIDE);
        match self.ask(b'R', want, bytes)? {
            Frame::Pixels(w, h, px) if w == want => image::RgbaImage::from_raw(w, h, px).ok_or_else(|| self.nonsense(bytes)),
            _ => Err(self.nonsense(bytes)),
        }
    }

    fn nonsense(&mut self, bytes: &[u8]) -> HelperError {
        self.stop();
        self.mark_bad(bytes, "the helper answered nonsense".into())
    }

    fn mark_bad(&mut self, bytes: &[u8], why: String) -> HelperError {
        self.bad.insert(Sha256::digest(bytes).into(), why.clone());
        HelperError::Bad(why)
    }

    fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.kill();
        }
    }

    fn start(&mut self) -> Result<(), HelperError> {
        if self.running.is_some() {
            return Ok(());
        }
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| HelperError::Unavailable(format!("it couldn't start: {e}")))?;
        self.starts += 1;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(HelperError::Unavailable("no pipe".into()));
        };
        let frames = read_frames(stdout);
        let (requests, queue) = mpsc::channel::<Vec<u8>>();
        let (done, written) = mpsc::channel::<bool>();
        std::thread::spawn(move || {
            let mut stdin = stdin;
            for msg in queue {
                let ok = stdin.write_all(&msg).and_then(|_| stdin.flush()).is_ok();
                let _ = done.send(ok);
                if !ok {
                    return;
                }
            }
        });
        let running = Running { child, requests, written, frames };
        match running.frames.recv_timeout(self.limits.start) {
            Ok(Ok(Frame::Hello)) => {
                self.running = Some(running);
                Ok(())
            }
            _ => {
                running.kill();
                Err(HelperError::Unavailable("it didn't say hello".into()))
            }
        }
    }

    /// Send one request and wait for its answer within the limits.
    fn ask(&mut self, op: u8, width: u32, bytes: &[u8]) -> Result<Frame, HelperError> {
        if bytes.len() as u64 > svg::MAX_SVG_BYTES {
            return Err(HelperError::Bad(format!("too big ({:.1} MB; at most 2 MB)", bytes.len() as f64 / 1_048_576.)));
        }
        // Remembered by the file alone, whatever the width: one that
        // timed out drawn wide is refused its size too.
        if let Some(why) = self.bad.get(&<[u8; 32]>::from(Sha256::digest(bytes))) {
            return Err(HelperError::Bad(why.clone()));
        }
        let mut msg = Vec::with_capacity(9 + bytes.len());
        msg.push(op);
        msg.extend_from_slice(&width.to_le_bytes());
        msg.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        msg.extend_from_slice(bytes);
        // A helper that went away before it had the whole request (one
        // that died while idle): that's never the file's fault. One new
        // helper, once; then "unavailable".
        for _ in 0..2 {
            self.start()?;
            let r = self.running.as_mut().expect("started");
            if r.child.try_wait().ok().flatten().is_some() {
                self.stop();
                self.start()?;
            }
            let r = self.running.as_mut().expect("started");
            while r.written.try_recv().is_ok() {}
            if r.requests.send(msg.clone()).is_err() {
                self.stop();
                continue;
            }
            match self.wait(bytes) {
                Waited::Answer(a) => return a,
                Waited::NotWritten => self.stop(),
            }
        }
        Err(HelperError::Unavailable("it can't be reached".into()))
    }

    /// The answer to the request just sent, within the limits.
    fn wait(&mut self, bytes: &[u8]) -> Waited {
        let started = Instant::now();
        loop {
            let r = self.running.as_mut().expect("started");
            let pid = r.child.id();
            let gone = match r.frames.recv_timeout(self.limits.poll) {
                Ok(Ok(Frame::Refused(why))) => return Waited::Answer(Err(self.mark_bad(bytes, why))),
                Ok(Ok(Frame::Hello)) => return Waited::Answer(Err(self.nonsense(bytes))),
                Ok(Ok(frame)) => return Waited::Answer(Ok(frame)),
                Ok(Err(why)) if why != CRASHED => {
                    self.stop();
                    return Waited::Answer(Err(self.mark_bad(bytes, format!("the helper failed on it: {why}"))));
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => true,
                Err(RecvTimeoutError::Timeout) => false,
            };
            if gone {
                // Crashed on the file only if it had all of it.
                let had_it = r.written.recv_timeout(Duration::from_millis(200)).unwrap_or(false);
                if !had_it {
                    return Waited::NotWritten;
                }
                // Stopped from outside (the parent's own limits kill only
                // below, never here): once, nothing to do with the file. But
                // the system's memory killer (Linux's, macOS's jetsam) stops
                // it the same way, every time: a second stop on one file
                // within 10 minutes makes it bad, so it isn't retried for
                // ever.
                if stopped_from_outside(&mut r.child) {
                    self.stop();
                    let key: [u8; 32] = Sha256::digest(bytes).into();
                    self.stopped.retain(|_, at| at.elapsed() < STOPPED_WINDOW);
                    if self.stopped.remove(&key).is_some() {
                        return Waited::Answer(Err(self.mark_bad(bytes, STOPPED_TWICE.into())));
                    }
                    self.stopped.insert(key, Instant::now());
                    return Waited::Answer(Err(HelperError::Unavailable("it was stopped from outside".into())));
                }
                self.stop();
                return Waited::Answer(Err(self.mark_bad(bytes, CRASHED.into())));
            }
            if started.elapsed() > self.limits.time {
                self.stop();
                return Waited::Answer(Err(self.mark_bad(bytes, format!("it took longer than {} s", self.limits.time.as_secs_f32()))));
            }
            let m = memory_of(pid).unwrap_or(0);
            self.last_memory = m;
            if m > self.limits.memory {
                self.stop();
                return Waited::Answer(Err(self.mark_bad(bytes, format!("it took more than {} MB", self.limits.memory >> 20))));
            }
        }
    }
}

/// Whether the helper, gone, was ended by a signal someone sends (kill,
/// a stop, a hang-up), not one a crash raises (a stack overflow or a
/// failed allocation aborts; a bad access is SIGSEGV or SIGBUS). Waits a
/// moment for it to be reaped; still running counts as a crash.
fn stopped_from_outside(child: &mut Child) -> bool {
    use std::os::unix::process::ExitStatusExt;
    let until = Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return matches!(status.signal(), Some(libc::SIGKILL | libc::SIGTERM | libc::SIGINT | libc::SIGHUP)),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => return false,
        }
    }
}

enum Waited {
    Answer(Result<Frame, HelperError>),
    /// The helper went away before it had the whole request.
    NotWritten,
}

/// SVGs as the hub, the server and the Mac ask for them: through the
/// helper (or, in tests, a fake).
pub trait SvgPictures: Send + Sync {
    /// Start the helper now if it isn't up (at launch, in the background),
    /// so the first picture doesn't wait for it. Nothing is remembered if
    /// it can't start: the next picture tries, as always. Blocks while it
    /// starts: never call it on the main thread.
    fn warm(&self) {}
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), HelperError>;
    fn render(&self, bytes: &[u8], width: u32) -> Result<image::RgbaImage, HelperError>;
    /// `size`, and the time the helper spent on it. Here the whole call;
    /// `SharedHelper` leaves out the wait for another caller's turn, so a
    /// caller's budget counts only its own pictures.
    fn size_timed(&self, bytes: &[u8]) -> (Result<(u32, u32), HelperError>, Duration) {
        let t = Instant::now();
        let r = self.size(bytes);
        (r, t.elapsed())
    }
    /// `render`, over white (for a PNG or JPEG).
    fn render_on_white(&self, bytes: &[u8], width: u32) -> Result<image::RgbImage, HelperError> {
        self.render(bytes, width).map(|i| svg::on_white(&i))
    }
}

/// One helper for every caller, behind its own lock (taken only for the
/// call, and never while a caller holds the engine's, the library's or
/// the hub's).
pub struct SharedHelper(Mutex<SvgHelper>);

impl SharedHelper {
    pub fn new(helper: SvgHelper) -> SharedHelper {
        SharedHelper(Mutex::new(helper))
    }

    fn with<T>(&self, f: impl FnOnce(&mut SvgHelper) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// How many helpers were started (tests).
    pub fn starts(&self) -> usize {
        self.with(|h| h.starts())
    }
}

impl SvgPictures for SharedHelper {
    fn warm(&self) {
        // Up already: nothing. Can't start: said by the next picture.
        let _ = self.with(|h| h.start());
    }
    fn size(&self, bytes: &[u8]) -> Result<(u32, u32), HelperError> {
        self.with(|h| h.size(bytes))
    }
    fn size_timed(&self, bytes: &[u8]) -> (Result<(u32, u32), HelperError>, Duration) {
        self.with(|h| {
            let t = Instant::now();
            let r = h.size(bytes);
            (r, t.elapsed())
        })
    }
    fn render(&self, bytes: &[u8], width: u32) -> Result<image::RgbaImage, HelperError> {
        self.with(|h| h.render(bytes, width))
    }
}

/// When this program can't be found to start again: every answer is
/// "unavailable".
struct NoHelper(String);

impl SvgPictures for NoHelper {
    fn size(&self, _: &[u8]) -> Result<(u32, u32), HelperError> {
        Err(HelperError::Unavailable(self.0.clone()))
    }
    fn render(&self, _: &[u8], _: u32) -> Result<image::RgbaImage, HelperError> {
        Err(HelperError::Unavailable(self.0.clone()))
    }
}

/// This program's one helper, started when first asked.
pub fn this_program() -> Arc<dyn SvgPictures> {
    static ONE: OnceLock<Arc<dyn SvgPictures>> = OnceLock::new();
    ONE.get_or_init(|| match SvgHelper::for_this_program() {
        Ok(h) => Arc::new(SharedHelper::new(h)),
        Err(e) => Arc::new(NoHelper(format!("this program wasn't found: {e}"))),
    })
    .clone()
}

/// How long a stop from outside is held against a file.
const STOPPED_WINDOW: Duration = Duration::from_secs(600);
const STOPPED_TWICE: &str = "the helper was stopped twice on this file";

/// Why, when the helper went away in the middle of a picture.
const CRASHED: &str = "it crashed the helper";

impl Drop for SvgHelper {
    fn drop(&mut self) {
        self.stop();
    }
}
