//! A saved page's folder: `page.html`, the copy as it came, and
//! `written.json`, what was typed in it. The app keeps that file itself:
//! WebKit's own storage can be cleared after a while without use, and
//! before macOS 14 can't be kept apart for each page.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// The folder's name for a claude.ai artifact link: the artifact's id.
/// `None` for any other link.
pub fn name_in_link(link: &str) -> Option<String> {
    let u = url::Url::parse(link.trim()).ok()?;
    if u.scheme() != "https" || u.host_str() != Some("claude.ai") || u.port().is_some() || !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let mut parts = u.path_segments()?;
    let id = match (parts.next()?, parts.next()?) {
        ("artifact", id) => id,
        ("code", "artifact") => parts.next()?,
        _ => return None,
    };
    let plain = (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (plain && parts.all(str::is_empty)).then(|| id.to_string())
}

/// Whether `link` is a page the assistant made (`Saved::make`): a plain
/// name as an attachment's link has it, `<words>-<hash>.html`. (A dot is in
/// no artifact's id, so neither can stand for the other.)
pub fn is_made(link: &str) -> bool {
    let Some((words, hash)) = link.strip_suffix(".html").and_then(|s| s.rsplit_once('-')) else { return false };
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=WORDS).contains(&words.len()) && words.bytes().all(plain) && hash.len() == HASH && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The name, and so the link, of a page called `title` whose content has
/// this SHA-256.
pub fn made_name(title: &str, sha256: &str) -> String {
    let mut words = String::new();
    for c in title.to_lowercase().chars() {
        match c {
            'a'..='z' | '0'..='9' => words.push(c),
            _ if words.ends_with('-') || words.is_empty() => {}
            _ => words.push('-'),
        }
    }
    words.truncate(WORDS);
    let words = Some(words.trim_end_matches('-')).filter(|w| !w.is_empty()).unwrap_or("page");
    format!("{words}-{}.html", sha256.get(..HASH).unwrap_or_default())
}

/// How much of a page's title and of its content's hash is in its name.
const WORDS: usize = 40;
const HASH: usize = 16;
/// The largest page the assistant may make, in bytes.
pub const LARGEST: usize = 512 * 1024;

/// `title` on one short line of plain characters, or `None`.
pub fn line(title: &str) -> Option<String> {
    let odd = |c: char| c.is_control() || matches!(c, '\u{AD}' | '\u{61C}' | '\u{180E}' | '\u{3164}' | '\u{E0000}'..='\u{E007F}' | '"' | '\u{201C}'..='\u{201F}' | '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{FFA0}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
    let words: String = title.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !odd(*c)).collect();
    let line: String = words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    (!line.is_empty()).then_some(line)
}

/// Why `html` can't be a page, if it can't.
pub fn check(html: &str) -> Result<(), &'static str> {
    if html.len() > LARGEST {
        return Err("it's larger than 512 KB");
    }
    let lower = html.trim().to_ascii_lowercase();
    if !(lower.starts_with("<!doctype html") || lower.starts_with("<html")) || html.contains('\0') {
        return Err("it isn't a whole HTML document (from <!DOCTYPE html>)");
    }
    if !lower.ends_with("</html>") {
        return Err("it's cut off (no </html> at its end)");
    }
    Ok(())
}

/// The page's own title, for the window and the question about Claude:
/// one short line of plain characters, or `None`.
pub fn title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let from = lower.find("<title>")? + "<title>".len();
    let to = from + lower[from..].find("</title>")?;
    // Marks a script could hide in are taken out after its entities.
    let words = html[from..to].replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    line(&words)
}

/// One saved page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    dir: PathBuf,
}

impl Saved {
    /// The page `link` was saved from, if a copy is in `pages`.
    pub fn find(pages: &Path, link: &str) -> Option<Saved> {
        let dir = pages.join(name_in_link(link).or_else(|| is_made(link).then(|| link.to_string()))?);
        // A real folder and file, never a link to somewhere else.
        let real = |p: &Path| std::fs::symlink_metadata(p).ok().map(|m| m.file_type());
        (real(&dir)?.is_dir() && real(&dir.join("page.html"))?.is_file()).then_some(Saved { dir })
    }

    /// Saves `html` (`check`ed), whose SHA-256 is `sha256` in hex, in a new
    /// folder of `pages`, whole or not at all: its link, and whether it's
    /// new. The name is made here; the same page again is the one there.
    pub fn make(pages: &Path, title: &str, html: &str, sha256: &str) -> io::Result<(String, bool)> {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
        let link = made_name(title, sha256);
        if !is_made(&link) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dir = pages.join(&link);
        if let Some(there) = Saved::find(pages, &link) {
            return if there.html()? == html.as_bytes() { Ok((link, false)) } else { Err(io::ErrorKind::AlreadyExists.into()) };
        }
        std::fs::create_dir_all(pages)?;
        let new = pages.join(format!(".{link}.new"));
        let _ = std::fs::remove_dir_all(&new);
        std::fs::DirBuilder::new().mode(0o700).create(&new)?;
        let whole = || {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(new.join("page.html"))?;
            f.write_all(html.as_bytes())?;
            f.sync_all()?;
            // Never over what's there: a folder that isn't empty stays.
            std::fs::rename(&new, &dir)
        };
        whole().inspect_err(|_| drop(std::fs::remove_dir_all(&new)))?;
        Ok((link, true))
    }

    /// Takes back a page `make` has just made (its link wasn't saved).
    pub fn take_back(pages: &Path, link: &str) {
        if let Some(s) = Saved::find(pages, link).filter(|_| is_made(link)) {
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }

    /// Whether the assistant made it.
    pub fn made(&self) -> bool {
        self.dir.file_name().and_then(|n| n.to_str()).is_some_and(is_made)
    }

    pub fn html(&self) -> io::Result<Vec<u8>> {
        std::fs::read(self.dir.join("page.html"))
    }

    /// Whether `address` is written in the page as it was saved. One its
    /// script puts together isn't, and could carry what's typed.
    pub(crate) fn names(&self, address: &str) -> bool {
        let html = self.html().unwrap_or_default();
        let html = String::from_utf8_lossy(&html).replace("&amp;", "&");
        html.contains(address) || address.strip_suffix('/').is_some_and(|a| !a.ends_with('/') && html.contains(a))
    }

    fn file(&self) -> PathBuf {
        self.dir.join("written.json")
    }

    /// What was kept: a list of names and values. Nothing yet: an empty one.
    pub fn written(&self) -> io::Result<Vec<u8>> {
        match std::fs::read(self.file()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(b"[]".to_vec()),
            r => r,
        }
    }

    /// Keeps `list` in place of what was there, whole or not at all.
    pub fn write(&self, list: &str) -> io::Result<()> {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let new = self.dir.join("written.json.new");
        let _ = std::fs::remove_file(&new);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        f.write_all(list.as_bytes())?;
        // In order on the disk, but not flushed to the last (`sync_all`): that
        // would hold the window at every word.
        // SAFETY: an open file's descriptor.
        if unsafe { libc::fsync(f.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        std::fs::rename(&new, self.file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_claude_artifact_link_names_a_page() {
        for (link, name) in [
            ("https://claude.ai/artifact/AbCd1234efGH", Some("AbCd1234efGH")),
            (" https://claude.ai/artifact/AbCd1234efGH/?x=1#y ", Some("AbCd1234efGH")),
            ("https://claude.ai/code/artifact/00000000-aaaa-4bbb-8ccc-000000000000", Some("00000000-aaaa-4bbb-8ccc-000000000000")),
            ("http://claude.ai/artifact/AbCd1234efGH", None),
            ("https://claude.ai.example/artifact/AbCd1234efGH", None),
            ("https://claude.ai@example.com/artifact/AbCd1234efGH", None),
            ("https://x@claude.ai/artifact/AbCd1234efGH", None),
            ("https://claude.ai/artifact/", None),
            ("https://claude.ai/artifact/../../etc", None),
            ("https://claude.ai/artifact/..%2F..%2Fetc%2F", None),
            ("https://claude.ai/artifact/AbCd1234efGH/more", None),
            ("https://claude.ai/chat/AbCd1234efGH", None),
        ] {
            assert_eq!(name_in_link(link).as_deref(), name, "{link}");
        }
    }

    #[test]
    fn a_title_is_one_short_plain_line() {
        assert_eq!(title("<head><TITLE>\n Balls &amp;\tjumps </TITLE>").as_deref(), Some("Balls & jumps"));
        assert_eq!(title("<title>a\u{202E}b\u{201D}\u{61C}</title>").as_deref(), Some("ab"), "it can't end the quote it stands in");
        assert_eq!(title(&format!("<title>{}</title>", "é".repeat(500))).unwrap().chars().count(), 60);
        assert_eq!(title("<title> </title>"), None);
        assert_eq!(title("<p>none"), None);
    }

    #[test]
    fn a_page_made_here_has_our_name_and_replaces_nothing() {
        let pages = std::env::temp_dir().join(format!("lsk-made-{}", std::process::id()));
        let (html, hash) = ("<!DOCTYPE html><p>a</html>", "0123456789abcdef0123");
        let (link, new) = Saved::make(&pages, "../../Éen  bal: /etc", html, hash).unwrap();
        assert_eq!((link.as_str(), new), ("en-bal-etc-0123456789abcdef.html", true));
        Saved::find(&pages, &link).unwrap().write("[1]").unwrap();
        assert_eq!(Saved::make(&pages, "../../Éen  bal: /etc", html, hash).unwrap(), (link.clone(), false));
        assert_eq!(Saved::find(&pages, &link).unwrap().written().unwrap(), b"[1]", "what's typed stays");
        assert!(Saved::make(&pages, "../../Éen  bal: /etc", "other", hash).is_err());
        assert_eq!(Saved::make(&pages, "日本", html, hash).unwrap().0, "page-0123456789abcdef.html");
        assert_eq!(std::fs::read_dir(&pages).unwrap().count(), 2, "nothing half made is left");
        Saved::take_back(&pages, &link);
        assert_eq!(Saved::find(&pages, &link), None);
        std::fs::remove_dir_all(&pages).unwrap();
        for no in ["report.html", "a-0123456789ABCDEF.html", "../a-0123456789abcdef.html", "a/b-0123456789abcdef.html", "-0123456789abcdef.html", ".a-0123456789abcdef.html"] {
            assert!(!is_made(no), "{no}");
        }
        assert!(check(html).is_ok() && check(&format!("<!DOCTYPE html>{}</html>", "x".repeat(LARGEST))).is_err());
        assert!(check("<p>part").is_err() && check("<!DOCTYPE html><p>cut").is_err());
    }

    #[test]
    fn what_is_typed_is_kept_beside_the_copy_it_belongs_to() {
        let pages = std::env::temp_dir().join(format!("lsk-lesson-{}", std::process::id()));
        let dir = pages.join("AbCd1234efGH");
        let link = "https://claude.ai/artifact/AbCd1234efGH";
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Saved::find(&pages, link), None, "no copy yet");
        std::os::unix::fs::symlink("/etc/hosts", dir.join("page.html")).unwrap();
        assert_eq!(Saved::find(&pages, link), None, "a link to a file elsewhere");
        std::fs::remove_file(dir.join("page.html")).unwrap();
        std::fs::write(dir.join("page.html"), "<p>made up").unwrap();
        let s = Saved::find(&pages, link).unwrap();
        assert_eq!(s.written().unwrap(), b"[]");
        s.write(r#"[["k","one"]]"#).unwrap();
        s.write(r#"[["k","two"]]"#).unwrap();
        assert_eq!(s.written().unwrap(), br#"[["k","two"]]"#);
        std::fs::write(dir.join("page.html"), "<a href='https://example.com'><a href='https://example.com/?a=1&amp;b=2'>").unwrap();
        assert!(s.names("https://example.com/") && s.names("https://example.com/?a=1&b=2"));
        assert!(!s.names("https://example.com/?a=1&b=2words") && !s.names("https://example.com/words"));
        std::fs::write(dir.join("page.html"), "<p>made up").unwrap();
        assert_eq!(s.html().unwrap(), b"<p>made up", "the copy is as it came");
        std::fs::remove_dir_all(&pages).unwrap();
    }
}
