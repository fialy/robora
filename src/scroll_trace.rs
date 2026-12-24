//! A scroll trace for finding paced scrolling's crawl on the owner's Mac
//! (scroll-trace-proposal.md), off unless the app is started with
//! `LSKILLS_SCROLL_TRACE=1`.
//!
//! **Numbers only.** A row is `Copy` (checked below), so it can't hold a
//! `String` or anything else that could carry a note's text, a title or
//! a slug. One file with a fixed name in the app's folder, made only when
//! the trace is on, mode 600. Nothing else reads it: sync and export work
//! from the library, and the only listing of the app's folder takes
//! `crash-*.txt` only (`feedback::latest_crash_in`). It stops by itself
//! after 5 minutes or 2 MB, whichever comes first.

use std::cell::RefCell;
use std::io::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The file's name, in the app's folder.
pub const FILE: &str = "scroll-trace.csv";
/// It stops after this long.
const MAX_TIME: Duration = Duration::from_secs(5 * 60);
/// Or once it's this big.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub fn on() -> bool {
    #[cfg(test)]
    if TEST_ON.get() {
        return true;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LSKILLS_SCROLL_TRACE").is_ok_and(|v| v == "1"))
}

/// One frame of the open note.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// The Workspace's render to its paint's end, in ms.
    pub work_ms: f32,
    /// Since the last frame's start, in ms.
    pub gap_ms: f32,
    /// The note's top and the extent its list knows, in points.
    pub top: f32,
    pub extent: f32,
    /// The pacer: 0 off, 1 fingers, 2 glide; its target and where it last
    /// put the note.
    pub mode: u8,
    pub target: f32,
    pub put: f32,
    /// Its "moved by something else" stops so far, and whether it's
    /// dropping the rest of a glide.
    pub jumps: u32,
    pub dropped: bool,
    /// Blocks laid out so far, and pictures' sizes arrived so far.
    pub laid_out: u32,
    pub pictures: u32,
    /// The format bar: shown, and where (window points; 0 when hidden).
    pub bar: bool,
    pub bar_x: f32,
    pub bar_y: f32,
    /// The editor is in a mouse selection (its button went down in the
    /// note and no release has reached it yet).
    pub selecting: bool,
    /// Whose frame: 0 the note, 1 a link's preview over it.
    pub view: u8,
    /// Pictures decoded so far (any view).
    pub decoded: u32,
}

/// One wheel event over the note.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wheel {
    pub dy: f32,
    /// AppKit's phase and momentum phase bits.
    pub phase: u16,
    pub momentum: u16,
    /// The pacer took it (else the list scrolled by it).
    pub taken: bool,
    /// Whose listener logged it: 0 the note, 1 a preview over it (both
    /// log an event over both).
    pub view: u8,
}

// A row can carry no text: both are `Copy`, which a `String` isn't.
const _: fn() = || {
    fn copy<T: Copy>() {}
    copy::<Frame>();
    copy::<Wheel>();
};

/// The CSV's columns; every row's cells are numbers.
pub const HEADER: &str = "kind,ms,work_ms,gap_ms,top,extent,mode,target,put,jumps,dropped,laid_out,pictures,bar,bar_x,bar_y,selecting,dy,phase,momentum,taken,view,decoded";

impl Frame {
    fn line(&self, ms: f32) -> String {
        format!(
            "frame,{ms:.2},{:.2},{:.2},{:.1},{:.1},{},{:.1},{:.1},{},{},{},{},{},{:.1},{:.1},{},,,,,{},{}",
            self.work_ms,
            self.gap_ms,
            self.top,
            self.extent,
            self.mode,
            self.target,
            self.put,
            self.jumps,
            self.dropped as u8,
            self.laid_out,
            self.pictures,
            self.bar as u8,
            self.bar_x,
            self.bar_y,
            self.selecting as u8,
            self.view,
            self.decoded
        )
    }
}

impl Wheel {
    fn line(&self, ms: f32) -> String {
        format!("wheel,{ms:.2},,,,,,,,,,,,,,,,{:.2},{},{},{},{},", self.dy, self.phase, self.momentum, self.taken as u8, self.view)
    }
}

/// Pictures' sizes that arrived (`picture_sizes`), counted.
static PICTURES: AtomicU32 = AtomicU32::new(0);

pub fn pictures_came(n: usize) {
    if on() {
        PICTURES.fetch_add(n as u32, Ordering::Relaxed);
    }
}

pub fn pictures() -> u32 {
    PICTURES.load(Ordering::Relaxed)
}

/// Pictures decoded (`image`'s decodes started), counted.
static DECODED: AtomicU32 = AtomicU32::new(0);

pub fn decode_started() {
    if on() {
        DECODED.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn decoded() -> u32 {
    DECODED.load(Ordering::Relaxed)
}

#[derive(Default)]
struct Trace {
    file: Option<std::fs::File>,
    began: Option<Instant>,
    written: u64,
    stopped: bool,
    frame_start: Option<Instant>,
    last_start: Option<Instant>,
}

thread_local! {
    static TRACE: RefCell<Trace> = RefCell::new(Trace::default());
    /// Tests turn it on for their own thread (the variable is the whole
    /// process's).
    #[cfg(test)]
    pub(crate) static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The file, made (mode 600) with its header on the first row.
fn open(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    // Never through a link: a link planted at the name would otherwise be
    // followed and its target emptied.
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(path)?;
    // Also if it was there before with another mode.
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    writeln!(f, "{HEADER}")?;
    Ok(f)
}

fn write(line: impl FnOnce(f32) -> String) {
    if !on() {
        return;
    }
    write_to(&crate::persistence::app_dir().join(FILE), line);
}

fn write_to(path: &std::path::Path, line: impl FnOnce(f32) -> String) {
    TRACE.with(|t| {
        let mut t = t.borrow_mut();
        if t.stopped {
            return;
        }
        let now = Instant::now();
        if t.file.is_none() {
            match open(path) {
                Ok(f) => {
                    eprintln!("scroll trace on: numbers only, to {FILE} in the app's folder (stops after 5 minutes or 2 MB)");
                    t.file = Some(f);
                    t.began = Some(now);
                }
                Err(e) => {
                    eprintln!("scroll trace: couldn't make its file ({e}); off");
                    t.stopped = true;
                    return;
                }
            }
        }
        let began = t.began.unwrap_or(now);
        let row = line(now.duration_since(began).as_secs_f32() * 1000.);
        if now.duration_since(began) > MAX_TIME || t.written + row.len() as u64 + 1 > MAX_BYTES {
            eprintln!("scroll trace: stopped (5 minutes or 2 MB)");
            t.stopped = true;
            t.file = None;
            return;
        }
        if let Some(f) = &mut t.file
            && writeln!(f, "{row}").is_ok()
        {
            t.written += row.len() as u64 + 1;
        }
    });
}

/// The Workspace's render begins.
pub fn frame_start() {
    if !on() {
        return;
    }
    TRACE.with(|t| t.borrow_mut().frame_start = Some(Instant::now()));
}

/// The frame's paint ended: its row, with the times filled in.
pub fn frame_end(mut f: Frame) {
    if !on() {
        return;
    }
    let now = Instant::now();
    TRACE.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(s) = t.frame_start.take() {
            f.work_ms = now.duration_since(s).as_secs_f32() * 1000.;
            if let Some(prev) = t.last_start {
                f.gap_ms = s.duration_since(prev).as_secs_f32() * 1000.;
            }
            t.last_start = Some(s);
        }
    });
    write(|ms| f.line(ms));
}

pub fn wheel(w: Wheel) {
    write(|ms| w.line(ms));
}

#[cfg(test)]
#[path = "scroll_trace_tests.rs"]
mod tests;
