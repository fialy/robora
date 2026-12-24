//! Reading a PDF he handed the AI (`docs/design/ai-read-files.md` §2):
//! macOS's PDFKit, in a short-lived helper process, so a broken or
//! hostile PDF can't crash or freeze the app. The helper is this binary
//! with `--read-pdf <copy> <what>`; it answers with one JSON line. The app
//! starts it with a cleared environment and stdin closed, limits its CPU
//! and memory, kills it after `WAIT`, and reads at most `ANSWER_MAX` of its
//! answer. Anything else from it (a crash, a hang, a cut or bad answer) is
//! "This PDF couldn't be read." Its name, path and text are never logged.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

pub const FLAG: &str = "--read-pdf";
/// How long the helper may take.
pub const WAIT: Duration = Duration::from_secs(20);
/// Its answer, at most.
pub const ANSWER_MAX: u64 = 16 << 20;
/// Its CPU time and memory, at most.
const CPU_SECS: u64 = 60;
const DATA_BYTES: u64 = 2 << 30;
/// Pages of text per call, and of pictures (as `view_image`).
pub const TEXT_PAGES: u32 = 10;
pub const PICTURE_PAGES: u32 = 6;

pub const CANT_READ: &str = "This PDF couldn\u{2019}t be read.";
pub const PASSWORD: &str = "This PDF has a password; open it in Preview, export it without one, and hand that over.";
pub const TOO_MANY_PAGES: &str = "That PDF has more than 300 pages, which is more than the assistant can take.";

/// What the helper is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// The page count.
    Count,
    /// Pages `from..=to` (from 1): each page's text, or its picture.
    Pages { from: u32, to: u32, pictures: bool },
}

impl Want {
    fn args(self) -> Vec<String> {
        match self {
            Want::Count => vec!["count".into()],
            Want::Pages { from, to, pictures } => vec![if pictures { "pictures" } else { "text" }.into(), from.to_string(), to.to_string()],
        }
    }

    fn parse(args: &[String]) -> Option<Want> {
        match args {
            [c] if c == "count" => Some(Want::Count),
            [k, f, t] if k == "text" || k == "pictures" => {
                let (from, to) = (f.parse().ok()?, t.parse().ok()?);
                (from >= 1 && to >= from && to - from < PICTURE_PAGES.max(TEXT_PAGES)).then_some(Want::Pages { from, to, pictures: k == "pictures" })
            }
            _ => None,
        }
    }
}

/// `"3"`, `"3-5"` or `"3–5"`, from 1: the first and last page.
pub fn page_range(s: &str) -> Option<(u32, u32)> {
    let s = s.trim();
    let (a, b) = s.split_once(['-', '\u{2013}']).unwrap_or((s, s));
    let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a >= 1 && b >= a).then_some((a, b))
}

// ---- the helper's side ----

/// `--read-pdf <file> <what…>`, in the helper: the answer's line.
pub fn serve(args: &[String]) -> String {
    let answer = match args.split_first() {
        Some((file, rest)) => match Want::parse(rest) {
            Some(want) => read_here(Path::new(file), want),
            None => Err("bad request"),
        },
        None => Err("bad request"),
    };
    match answer {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// The helper's run: its answer on stdout, then out.
pub fn run_helper(args: &[String]) -> ! {
    use std::io::Write;
    let line = objc2::rc::autoreleasepool(|_| serve(args));
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    std::process::exit(0);
}

/// The error the helper says for a password.
const LOCKED: &str = "password";

#[cfg(target_os = "macos")]
fn read_here(file: &Path, want: Want) -> Result<Value, &'static str> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_foundation::{NSDictionary, NSString, NSURL, NSSize};
    use objc2_pdf_kit::{PDFDocument, PDFDisplayBox};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    let doc = unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) }.ok_or("broken")?;
    if unsafe { doc.isLocked() } {
        return Err(LOCKED);
    }
    let count = unsafe { doc.pageCount() } as u32;
    let Want::Pages { from, to, pictures } = want else {
        return Ok(json!({ "pages": count }));
    };
    let mut pages = Vec::new();
    for n in from..=to.min(count) {
        let Some(page) = (unsafe { doc.pageAtIndex((n - 1) as usize) }) else { continue };
        let text = unsafe { page.string() }.map(|s| s.to_string()).unwrap_or_default();
        if !pictures && !text.trim().is_empty() {
            pages.push(json!({ "n": n, "text": text }));
            continue;
        }
        // Its picture: asked for, or a page with no text (a scan).
        let b = unsafe { page.boundsForBox(PDFDisplayBox::MediaBox) };
        let (w, h) = (b.size.width.max(1.), b.size.height.max(1.));
        let k = crate::mcp::MAX_SIDE as f64 / w.max(h);
        let img = unsafe { page.thumbnailOfSize_forBox(NSSize::new((w * k).round(), (h * k).round()), PDFDisplayBox::MediaBox) };
        let png = img
            .TIFFRepresentation()
            .and_then(|t| NSBitmapImageRep::imageRepWithData(&t))
            .and_then(|r| unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) });
        let sent = png.ok_or("picture").and_then(|d| crate::mcp::scaled_jpeg_of(&d.to_vec()).map_err(|_| "picture"))?;
        pages.push(json!({ "n": n, "jpeg": crate::mcp::image_part(&sent)["data"], "scan": text.trim().is_empty() }));
    }
    Ok(json!({ "count": count, "pages": pages }))
}

#[cfg(not(target_os = "macos"))]
fn read_here(_: &Path, _: Want) -> Result<Value, &'static str> {
    Err("broken")
}

// ---- the app's side ----

#[cfg(test)]
thread_local! {
    /// Tests: the helper run in this process instead of as one (the test
    /// binary isn't the app's). Off for the tests of the process itself.
    pub static IN_PROCESS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Ask the helper about `file` (a private copy): its answer, or why not,
/// in a plain sentence.
pub fn ask(file: &Path, want: Want) -> Result<Value, String> {
    #[cfg(test)]
    if IN_PROCESS.with(|p| p.get()) {
        let mut args = vec![file.to_string_lossy().into_owned()];
        args.extend(want.args());
        return answer(serve(&args).as_bytes());
    }
    let program = std::env::current_exe().map_err(|_| CANT_READ.to_string())?;
    let mut args = vec![FLAG.to_string(), file.to_string_lossy().into_owned()];
    args.extend(want.args());
    answer(&run(&program, &args, WAIT)?)
}

fn answer(line: &[u8]) -> Result<Value, String> {
    let v: Value = serde_json::from_slice(line).map_err(|_| CANT_READ.to_string())?;
    match v["error"].as_str() {
        Some(LOCKED) => Err(PASSWORD.into()),
        Some(_) => Err(CANT_READ.into()),
        None => Ok(v),
    }
}

/// `program args…` as the helper is run: a cleared environment, stdin
/// closed, its CPU and memory limited, killed after `wait`; its stdout, at
/// most `ANSWER_MAX`. Anything but a clean exit is `CANT_READ`.
pub fn run(program: &Path, args: &[String], wait: Duration) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(program);
    cmd.args(args).env_clear().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            let cpu = libc::rlimit { rlim_cur: CPU_SECS, rlim_max: CPU_SECS };
            let data = libc::rlimit { rlim_cur: DATA_BYTES, rlim_max: DATA_BYTES };
            libc::setrlimit(libc::RLIMIT_CPU, &cpu);
            libc::setrlimit(libc::RLIMIT_DATA, &data);
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|_| CANT_READ.to_string())?;
    let out = child.stdout.take().ok_or_else(|| CANT_READ.to_string())?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.take(ANSWER_MAX + 1).read_to_end(&mut buf);
        buf
    });
    let until = std::time::Instant::now() + wait;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => break None,
        }
    };
    let Some(status) = status.filter(|s| s.success()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(CANT_READ.into());
    };
    let buf = reader.join().map_err(|_| CANT_READ.to_string())?;
    if buf.len() as u64 > ANSWER_MAX {
        return Err(CANT_READ.into());
    }
    let _ = status;
    Ok(buf)
}

#[cfg(test)]
#[path = "pdf_tests.rs"]
pub(crate) mod tests;
