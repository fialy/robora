//! "A new version is available": once a day, a plain GET of the site's
//! `updates/mac.json` (format: docs/update-file.md on b3), with nothing
//! but the app's name and version in the User-Agent: no cookies, no
//! query, no ids, nothing about the library. A failed request or a file
//! that doesn't parse says nothing; the next day tries again. The update
//! is offered as a link for the browser; nothing is downloaded or
//! installed here.

use learning_skills_requests::Fetch as _;
use serde_json::Value;

/// Where the update file is.
// TODO(beta-launch.md, Builder 1 step 6): the site's real host, once it's
// deployed. A placeholder that never resolves until then.
pub const UPDATE_URL: &str = "https://updates.example.invalid/updates/mac.json";

/// When the last check was made (unix seconds), in the library's meta.
pub const CHECKED_KEY: &str = "update.checked";

/// The longest a check waits.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What the app does with the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// A newer version: shown with its one-line notes (plain text).
    Update { version: String, url: String, notes: String },
    /// This version isn't supported any more: download the latest.
    Unsupported { version: String, url: String },
}

/// `MAJOR.MINOR.PATCH` as numbers (0.10.0 is newer than 0.9.0).
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim().split('.');
    let n = |p: Option<&str>| p.and_then(|p| p.parse::<u64>().ok());
    let v = (n(parts.next())?, n(parts.next())?, n(parts.next())?);
    parts.next().is_none().then_some(v)
}

/// A macOS version ("12.0", "26.2.1") as numbers, missing parts 0.
fn parse_macos(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim().split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next().unwrap_or(Some(0))?;
    let patch = parts.next().unwrap_or(Some(0))?;
    Some((major, minor, patch))
}

/// The notes as they may be shown: one line, plain text, at most 280
/// characters. Any `<` or `>` (the file promises none) and they're not
/// shown at all.
fn clean_notes(notes: &str) -> String {
    if notes.contains('<') || notes.contains('>') {
        return String::new();
    }
    let one_line = notes.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.chars().take(280).collect()
}

/// What to offer, from the update file's text, for this app's `current`
/// version on macOS `macos`. Nothing for a file that doesn't parse, of
/// a format this app doesn't know, with no https `url`, or for a newer
/// macOS than this Mac's.
pub fn offer(file: &str, current: &str, macos: &str) -> Option<Offer> {
    let v: Value = serde_json::from_str(file).ok()?;
    if v.get("format")?.as_u64()? != 1 {
        return None;
    }
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let url = s("url");
    if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
        return None;
    }
    let latest = parse_version(s("version"))?;
    let ours = parse_version(current)?;
    if let (Some(needs), Some(have)) = (parse_macos(s("minimum_macos")), parse_macos(macos))
        && have < needs
    {
        return None;
    }
    let version = s("version").trim().to_string();
    if let Some(min) = parse_version(s("minimum_version"))
        && ours < min
        && min <= latest
    {
        return Some(Offer::Unsupported { version, url: url.to_string() });
    }
    (latest > ours).then(|| Offer::Update { version, url: url.to_string(), notes: clean_notes(s("notes")) })
}

/// A check is due if none was made, or the last was a day ago or more
/// (or in the future: the clock was moved back).
pub fn due(last: Option<i64>, now: i64) -> bool {
    match last {
        None => true,
        Some(t) => now - t >= 24 * 60 * 60 || t > now,
    }
}

/// The User-Agent sent: the app's name and version, nothing else.
pub fn user_agent() -> &'static str {
    concat!("learning-skills-app/", env!("CARGO_PKG_VERSION"))
}

/// GET `url`: the body, or None on any failure (said to nobody).
pub fn fetch(url: &str) -> Option<String> {
    // A plain request: no query string (no ids can ride along).
    if url.contains('?') || url.contains('#') {
        return None;
    }
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).redirects(0).build();
    let resp = agent.get(url).set("User-Agent", user_agent()).set("Accept", "application/json").fetch().ok()?;
    // Only the file itself: a redirect (3xx) isn't followed or read.
    if resp.status() != 200 {
        return None;
    }
    use std::io::Read;
    let mut body = String::new();
    // The file is a few hundred bytes; more is not this file.
    resp.into_reader().take(64 * 1024).read_to_string(&mut body).ok()?;
    Some(body)
}

/// The text the launch notice shows for `o`.
pub fn notice_text(o: &Offer) -> String {
    match o {
        Offer::Update { version, .. } => format!("Version {version} is available. Settings \u{203a} About has the download."),
        Offer::Unsupported { version, .. } => {
            format!("This version is no longer supported. Version {version} is in Settings \u{203a} About.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(version: &str, min: &str, url: &str, macos: &str, notes: &str) -> String {
        serde_json::json!({
            "format": 1, "name": "Example", "version": version, "minimum_version": min,
            "url": url, "notes": notes, "published": "2027-01-10", "minimum_macos": macos,
            "a_key_from_later": true,
        })
        .to_string()
    }
    const DMG: &str = "https://example.org/download/Example-0.2.0.dmg";

    #[test]
    fn a_newer_version_is_offered_with_its_notes() {
        let f = file("0.2.0", "0.1.0", DMG, "12.0", "Faster sync.");
        assert_eq!(
            offer(&f, "0.1.0", "26.2"),
            Some(Offer::Update { version: "0.2.0".into(), url: DMG.into(), notes: "Faster sync.".into() })
        );
        // The same or older: nothing.
        assert_eq!(offer(&f, "0.2.0", "26.2"), None);
        assert_eq!(offer(&f, "0.3.0", "26.2"), None);
    }

    #[test]
    fn versions_compare_as_numbers() {
        let f = file("0.10.0", "0.1.0", DMG, "12.0", "");
        assert!(matches!(offer(&f, "0.9.0", "26.2"), Some(Offer::Update { .. })));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.x.3"), None);
    }

    #[test]
    fn below_the_minimum_version_it_says_so() {
        let f = file("0.5.0", "0.3.0", DMG, "12.0", "");
        assert_eq!(offer(&f, "0.2.9", "26.2"), Some(Offer::Unsupported { version: "0.5.0".into(), url: DMG.into() }));
        assert!(notice_text(&offer(&f, "0.2.9", "26.2").unwrap()).contains("no longer supported"));
    }

    #[test]
    fn what_isnt_offered() {
        // An older macOS than the release needs.
        assert_eq!(offer(&file("0.2.0", "0.1.0", DMG, "27.1", ""), "0.1.0", "26.2"), None);
        assert!(offer(&file("0.2.0", "0.1.0", DMG, "26.2", ""), "0.1.0", "26.2.1").is_some());
        // No url (a preview build), or not https.
        assert_eq!(offer(&file("0.2.0", "0.1.0", "", "12.0", ""), "0.1.0", "26.2"), None);
        assert_eq!(offer(&file("0.2.0", "0.1.0", "http://example.org/a.dmg", "12.0", ""), "0.1.0", "26.2"), None);
        assert_eq!(offer(&file("0.2.0", "0.1.0", "javascript:alert(1)", "12.0", ""), "0.1.0", "26.2"), None);
        // A format this app doesn't know, or no format.
        let f2 = file("0.2.0", "0.1.0", DMG, "12.0", "").replace("\"format\":1", "\"format\":2");
        assert!(f2.contains("\"format\":2"));
        assert_eq!(offer(&f2, "0.1.0", "26.2"), None);
        assert_eq!(offer(r#"{"version":"0.2.0","url":"https://x.org/a.dmg"}"#, "0.1.0", "26.2"), None);
        // Not JSON at all (a captive portal's page, say).
        assert_eq!(offer("<html>Sign in to Wi-Fi</html>", "0.1.0", "26.2"), None);
    }

    #[test]
    fn notes_are_one_line_of_plain_text() {
        assert_eq!(clean_notes("Faster sync\nand  fixes."), "Faster sync and fixes.");
        assert_eq!(clean_notes("<script>x</script>"), "");
        assert_eq!(clean_notes(&"a".repeat(500)).chars().count(), 280);
    }

    #[test]
    fn at_most_once_a_day() {
        let day = 24 * 60 * 60;
        assert!(due(None, 1000));
        assert!(!due(Some(1000), 1000 + day - 1));
        assert!(due(Some(1000), 1000 + day));
        assert!(due(Some(1000 + day), 1000), "the clock moved back");
    }

    /// The request itself: GET, the User-Agent with the name and version
    /// only, and no query, cookie or anything else about you.
    #[test]
    fn the_check_is_a_plain_get_with_the_apps_name_only() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let body = r#"{"format":1}"#;
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body.as_bytes());
            }
        });
        let got = fetch(&format!("http://127.0.0.1:{port}/updates/mac.json")).unwrap();
        assert_eq!(got, r#"{"format":1}"#);
        let req = rx.recv().unwrap();
        let mut lines = req.lines();
        assert_eq!(lines.next(), Some("GET /updates/mac.json HTTP/1.1"));
        let headers: Vec<String> = lines.take_while(|l| !l.is_empty()).map(|l| l.split(':').next().unwrap().to_ascii_lowercase()).collect();
        let allowed = ["host", "user-agent", "accept", "accept-encoding"];
        assert!(headers.iter().all(|h| allowed.contains(&h.as_str())), "only {allowed:?}: {headers:?}");
        assert!(req.contains(&format!("User-Agent: learning-skills-app/{}\r\n", env!("CARGO_PKG_VERSION"))), "{req}");
        // A URL with a query is never sent.
        assert_eq!(fetch(&format!("http://127.0.0.1:{port}/updates/mac.json?id=1")), None);
    }

    /// The file is read from our host only, never through a redirect (one
    /// could land on plain http).
    #[test]
    fn a_redirect_is_not_followed() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<usize>();
        std::thread::spawn(move || {
            let mut served = 0;
            l.set_nonblocking(false).unwrap();
            for s in l.incoming().take(2) {
                let Ok(mut s) = s else { break };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                served += 1;
                let reply = if served == 1 {
                    format!("HTTP/1.1 301 Moved Permanently\r\nLocation: http://127.0.0.1:{port}/elsewhere.json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    let body = r#"{"format":1}"#;
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                };
                let _ = s.write_all(reply.as_bytes());
                let _ = tx.send(served);
            }
        });
        assert_eq!(fetch(&format!("http://127.0.0.1:{port}/updates/mac.json")), None);
        assert_eq!(rx.recv().unwrap(), 1);
        // The redirect's target was never asked for.
        assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    }

    #[test]
    fn a_failed_check_is_silent() {
        assert_eq!(fetch("http://127.0.0.1:1/updates/mac.json"), None);
    }
}
