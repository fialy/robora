//! Help → Send feedback…, and the local crash log a tester can include.
//!
//! The mail carries the app's and macOS's versions and nothing from the
//! library. A crash writes `crashes/crash-<time>.txt` next to the library:
//! the versions, where the app stopped and a backtrace, with the home
//! folder written "~" and quoted text in the panic message left out (a
//! panic on a string can quote the note's text). Nothing is sent by
//! itself: "Send feedback…" asks whether to put the latest report in the
//! mail, which the tester sees before sending.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where feedback goes.
// TODO(beta-launch.md, Builder 1 step 4): the owner's chosen feedback
// address. Never a personal address.
pub const FEEDBACK_ADDRESS: &str = "feedback@example.invalid";

/// The mail's subject.
const SUBJECT: &str = "Robora feedback";

/// At most this much of a crash report goes in a mail (a `mailto:` URL
/// that's too long doesn't open).
const MAX_REPORT_IN_MAIL: usize = 6000;

/// Backtrace lines kept in a crash report.
const MAX_FRAMES_LINES: usize = 60;

/// The versions, once: the panic hook doesn't start programs.
fn versions() -> &'static (String, String) {
    static V: OnceLock<(String, String)> = OnceLock::new();
    V.get_or_init(|| (env!("CARGO_PKG_VERSION").to_string(), crate::library_error::macos_version()))
}

/// The address to write to, if this build has one: the placeholder
/// (`….invalid`) is none.
pub fn usable(address: &str) -> Option<&str> {
    (!address.is_empty() && !address.ends_with(".invalid")).then_some(address)
}

/// What Send Feedback… goes by: this build's address, and whether macOS
/// has an app for email links.
#[derive(Clone, Copy, Debug, Default)]
pub struct Setup {
    pub address: Option<&'static str>,
    pub mail_app: bool,
}

#[cfg(test)]
thread_local! {
    static FOR_TESTS: std::cell::Cell<Option<Setup>> = const { std::cell::Cell::new(None) };
}

/// The tests' own setup (`Setup::default()` gives the real one back).
#[cfg(test)]
pub fn set_for_tests(setup: Setup) {
    FOR_TESTS.set((setup.address.is_some()).then_some(setup));
}

fn setup() -> Setup {
    #[cfg(test)]
    if let Some(s) = FOR_TESTS.get() {
        return s;
    }
    Setup { address: Some(FEEDBACK_ADDRESS), mail_app: mail_app() }
}

/// macOS has an app that opens `mailto:` links (Mail, or another set as
/// the default).
#[cfg(target_os = "macos")]
fn mail_app() -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSString, NSURL};
    let Some(url) = NSURL::URLWithString(&NSString::from_str("mailto:")) else { return false };
    let workspace: *mut AnyObject = unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] };
    if workspace.is_null() {
        return false;
    }
    let app: *mut AnyObject = unsafe { msg_send![workspace, URLForApplicationToOpenURL: &*url] };
    !app.is_null()
}

#[cfg(not(target_os = "macos"))]
fn mail_app() -> bool {
    true
}

/// The versions, as Copy Details copies them.
fn version_lines(version: &str, macos: &str) -> String {
    format!("Robora {version}\nmacOS {macos}\n")
}

/// The `mailto:` URL "Send feedback…" opens: the address, a subject, and a
/// body with three lines to fill in, the versions, and `crash` if the
/// tester chose to include it.
pub fn mail_url(address: &str, version: &str, macos: &str, crash: Option<&str>) -> String {
    let mut body = format!("What I did:\n\n\nWhat happened:\n\n\nWhat I expected:\n\n\n\u{2014}\n{}", version_lines(version, macos));
    if let Some(report) = crash {
        let report: String = report.chars().take(MAX_REPORT_IN_MAIL).collect();
        body.push_str("\nThe latest crash report:\n\n");
        body.push_str(&report);
    }
    format!("mailto:{address}?subject={}&body={}", encode(SUBJECT), encode(&body))
}

/// Percent-encoding for a URL's query: everything but the unreserved
/// characters (RFC 3986), byte by byte.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What "Copy details" copies for an error: the app's and macOS's
/// versions, what failed, and the technical text, with the home folder
/// written "~" (the same shape as the library-error screen's).
pub fn details(what: &str, error: &str) -> String {
    let (version, macos) = versions();
    details_for(version, macos, what, error, dirs::home_dir().as_deref().and_then(|h| h.to_str()))
}

fn details_for(version: &str, macos: &str, what: &str, error: &str, home: Option<&str>) -> String {
    tilde_all(&format!("Robora {version}\nmacOS {macos}\n{what}: {error}\n"), home)
}

/// The crash log's folder, next to the library.
pub fn crash_dir() -> PathBuf {
    crate::persistence::db_path().with_file_name("crashes")
}

/// A panic's message with quoted text left out: what's between backticks,
/// or double or single quotes, becomes "…". `str` slicing panics quote
/// the string they were slicing, which may be a note's text.
fn redact(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '`' => '`',
            '"' => '"',
            // A single quote only opens a quote after a space or at the
            // start ("it's" stays as it is).
            '\'' if out.is_empty() || out.ends_with(' ') || out.ends_with('(') => '\'',
            _ => {
                out.push(c);
                continue;
            }
        };
        let rest: String = chars.clone().collect();
        match rest.find(close) {
            Some(n) => {
                out.push(c);
                out.push('…');
                out.push(close);
                // Skip the quoted text and its closing quote.
                for _ in 0..rest[..n].chars().count() + 1 {
                    chars.next();
                }
            }
            None => out.push(c),
        }
    }
    out
}

/// `text` with the home folder written "~".
fn tilde_all(text: &str, home: Option<&str>) -> String {
    match home.filter(|h| h.len() > 1) {
        Some(h) => text.replace(h.trim_end_matches('/'), "~"),
        None => text.to_string(),
    }
}

/// A crash report: the versions, the thread, where it stopped, the
/// message (quotes left out) and the backtrace, home written "~".
pub fn crash_report(version: &str, macos: &str, thread: &str, location: &str, message: &str, backtrace: &str, home: Option<&str>) -> String {
    let frames: Vec<&str> = backtrace.lines().take(MAX_FRAMES_LINES).collect();
    let report = format!(
        "Robora {version}\nmacOS {macos}\nThread: {thread}\nAt: {location}\nPanic: {}\n\nBacktrace:\n{}\n",
        redact(message),
        frames.join("\n")
    );
    tilde_all(&report, home)
}

/// The newest crash report in `dir`: its file and text.
pub fn latest_crash_in(dir: &Path) -> Option<(PathBuf, String)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("crash-") && n.ends_with(".txt")))
        .collect();
    // Names carry the time, zero-padded: the last is the newest.
    files.sort();
    let path = files.pop()?;
    let text = std::fs::read_to_string(&path).ok()?;
    Some((path, text))
}

/// The file a crash at `secs` is written to.
fn crash_file(dir: &Path, secs: u64) -> PathBuf {
    dir.join(format!("crash-{secs:012}.txt"))
}

/// `report` added to the file for `secs` in `dir`. A second panic in
/// the same second (often the abort the first one led to) goes after the
/// first, under a rule, so neither is lost.
fn write_crash(dir: &Path, secs: u64, report: &str) {
    use std::io::Write;
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = crash_file(dir, secs);
    let after = std::fs::metadata(&path).is_ok_and(|m| m.len() > 0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(if after { format!("\n----\n\n{report}") } else { report.to_string() }.as_bytes());
    }
}

/// Write each panic's report to `crash_dir()`, then do what Rust does
/// anyway (print it to stderr).
pub fn install_crash_log() {
    let _ = versions();
    let dir = crash_dir();
    let home = dirs::home_dir().and_then(|h| h.to_str().map(str::to_string));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Caught there: a lost connection, not a crash.
        if learning_skills_requests::sending() {
            return;
        }
        let (version, macos) = versions();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let location = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let report = crash_report(version, macos, &thread, &location, &message, &bt, home.as_deref());
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        write_crash(&dir, secs, &report);
        default(info);
    }));
}

/// "Send feedback…". No address in this build: it says so, with Copy
/// Details. No app for email links: the address, to copy. Otherwise, if
/// there's a crash report, ask whether to include it; then open the mail.
pub fn send_feedback(window: &mut gpui::Window, cx: &mut gpui::App) {
    let (version, macos) = versions().clone();
    let set = setup();
    let lines = version_lines(&version, &macos);
    let Some(address) = set.address.and_then(usable) else {
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            "Feedback isn\u{2019}t set up in this build yet.",
            Some("Copy the details and send them to the person who gave you this build."),
            &[gpui::PromptButton::new("Copy Details"), gpui::PromptButton::ok("OK")],
            cx,
        );
        copy_on(answer, vec![(0, lines)], cx);
        return;
    };
    if !set.mail_app {
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            "No email app is set up on this Mac.",
            Some(&format!("Write to {address} from any email you use, with the details.")),
            &[gpui::PromptButton::new("Copy Address"), gpui::PromptButton::new("Copy Details"), gpui::PromptButton::ok("OK")],
            cx,
        );
        copy_on(answer, vec![(0, address.to_string()), (1, lines)], cx);
        return;
    }
    let Some((path, report)) = latest_crash_in(&crash_dir()) else {
        cx.open_url(&mail_url(address, &version, &macos, None));
        return;
    };
    let when = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| crate::study::fmt_date(d.as_secs() as i64))
        .unwrap_or_default();
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        "Include the latest crash report?",
        Some(&format!(
            "From {when}. It has the app's and macOS's versions and where the app stopped, and no note text. You'll see it in the mail before you send it."
        )),
        &[gpui::PromptButton::ok("Include It"), gpui::PromptButton::new("Don't Include"), gpui::PromptButton::cancel("Cancel")],
        cx,
    );
    cx.spawn(async move |cx| {
        let Ok(choice) = answer.await else { return };
        let crash = match choice {
            0 => Some(report.as_str()),
            1 => None,
            _ => return,
        };
        let url = mail_url(address, &version, &macos, crash);
        cx.update(|cx| cx.open_url(&url));
    })
    .detach();
}

/// When the dialog's answer is one of `copies`' buttons, its text to the
/// clipboard.
fn copy_on(answer: impl std::future::Future<Output = Result<usize, impl Sized>> + 'static, copies: Vec<(usize, String)>, cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        let Ok(choice) = answer.await else { return };
        if let Some((_, text)) = copies.into_iter().find(|(i, _)| *i == choice) {
            cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)));
        }
    })
    .detach();
}

#[cfg(test)]
#[path = "feedback_tests.rs"]
mod prompt_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The URL's query, decoded.
    fn decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_feedback_mail_has_the_versions_and_nothing_from_the_library() {
        let url = mail_url(FEEDBACK_ADDRESS, "0.1.0", "26.2", None);
        assert!(url.starts_with("mailto:feedback@example.invalid?subject="), "{url}");
        // One query, encoded: no raw spaces, newlines or extra separators.
        assert!(!url.contains(' ') && !url.contains('\n'), "{url}");
        assert_eq!(url.matches('&').count(), 1, "{url}");
        let body = decode(url.split("&body=").nth(1).unwrap());
        assert!(body.contains("Robora 0.1.0\nmacOS 26.2\n"), "{body}");
        assert!(!body.contains("crash"), "no report unless chosen: {body}");
        assert_eq!(decode(url.split("subject=").nth(1).unwrap().split('&').next().unwrap()), "Robora feedback");
        // A chosen report goes in, kept to a size a mail URL takes.
        let big = "x".repeat(20_000);
        let with = decode(mail_url(FEEDBACK_ADDRESS, "0.1.0", "26.2", Some(&big)).split("&body=").nth(1).unwrap());
        assert!(with.contains("The latest crash report:"));
        assert_eq!(with.split("The latest crash report:").nth(1).unwrap().matches('x').count(), MAX_REPORT_IN_MAIL);
    }

    #[test]
    fn the_crash_report_names_no_home_folder_and_quotes_no_text() {
        let home = "/Users/someone";
        let message = "byte index 3 is not a char boundary; it is inside 'é' (bytes 2..4) of `my secret note text`";
        let bt = "   0: std::backtrace\n             at /Users/someone/.cargo/registry/src/x.rs:10:5\n   1: learning_skills_app::editor\n             at /Users/someone/development/app/src/editor/mod.rs:42:9";
        let r = crash_report("0.1.0", "26.2", "main", "/Users/someone/development/app/src/editor/mod.rs:42", message, bt, Some(home));
        assert!(!r.contains("/Users/someone"), "{r}");
        assert!(!r.contains("someone"), "{r}");
        assert!(r.contains("at ~/.cargo/registry/src/x.rs:10:5"), "{r}");
        assert!(r.contains("At: ~/development/app/src/editor/mod.rs:42"), "{r}");
        assert!(!r.contains("my secret note text"), "{r}");
        assert!(r.contains("of `…`"), "{r}");
        assert!(r.starts_with("Robora 0.1.0\nmacOS 26.2\nThread: main\n"), "{r}");
        // Quotes in plain words stay.
        assert_eq!(redact("it's \"a title\" and 'b' (\"c\")"), "it's \"…\" and '…' (\"…\")");
        assert_eq!(redact("called `Option::unwrap()` on a `None` value"), "called `…` on a `…` value");
        assert_eq!(redact("an unclosed ` quote"), "an unclosed ` quote");
    }

    /// Run by `a_panic_leaves_a_report_in_the_support_folder` in a child
    /// process with a scratch HOME: the real hook, a real panic.
    #[test]
    #[ignore]
    fn panics_with_the_crash_log_on() {
        if std::env::var("LSK_CRASH_CHILD").is_err() {
            return;
        }
        // The parent gave this child a temporary HOME: its data folder.
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        crate::persistence::use_test_dir(&home.join("Library/Application Support/learning-skills-app"));
        install_crash_log();
        let note = String::from("é my secret note text");
        let _ = &note[..1];
    }

    #[test]
    fn a_panic_leaves_a_report_in_the_support_folder() {
        let home = std::env::temp_dir().join(format!("lsk-crash-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "feedback::tests::panics_with_the_crash_log_on", "--ignored", "--test-threads=1"])
            .env("HOME", &home)
            .env("LSK_CRASH_CHILD", "1")
            .output()
            .unwrap();
        assert!(!out.status.success(), "the child panicked");
        let dir = home.join("Library/Application Support/learning-skills-app/crashes");
        let (_, report) = latest_crash_in(&dir).expect("a report was written");
        assert!(report.starts_with(&format!("Robora {}\nmacOS ", env!("CARGO_PKG_VERSION"))), "{report}");
        assert!(report.contains("At: src/feedback.rs:"), "{report}");
        assert!(report.contains("is not a char boundary"), "{report}");
        assert!(!report.contains("secret note text"), "{report}");
        let home_s = home.to_str().unwrap();
        assert!(!report.contains(home_s), "{report}");
        assert!(report.contains("Backtrace:"), "{report}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn copied_details_name_the_versions_and_no_home_folder() {
        let d = details_for("0.1.0", "26.2", "Sync with iPhone", "bind /Users/someone/x: address in use", Some("/Users/someone"));
        assert_eq!(d, "Robora 0.1.0\nmacOS 26.2\nSync with iPhone: bind ~/x: address in use\n");
    }

    #[test]
    fn the_newest_crash_report_is_the_one_offered() {
        let dir = std::env::temp_dir().join(format!("lsk-crashes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(latest_crash_in(&dir).is_none(), "no folder, nothing offered");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(crash_file(&dir, 999), "older").unwrap();
        std::fs::write(crash_file(&dir, 1_797_809_400), "newer").unwrap();
        std::fs::write(dir.join("notes.txt"), "not a report").unwrap();
        let (p, text) = latest_crash_in(&dir).unwrap();
        assert_eq!((p, text.as_str()), (crash_file(&dir, 1_797_809_400), "newer"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two panics in the same second (the cause, then the abort it led
    /// to) both stay, in order, in that second's report.
    #[test]
    fn two_panics_in_one_second_keep_both_reports() {
        let dir = std::env::temp_dir().join(format!("lsk-crashes-twice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write_crash(&dir, 1_797_809_400, "first: the cause\n");
        write_crash(&dir, 1_797_809_400, "second: the abort\n");
        let (_, text) = latest_crash_in(&dir).unwrap();
        let (a, b) = (text.find("first: the cause").expect("the first kept"), text.find("second: the abort").expect("the second kept"));
        assert!(a < b, "in order: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
