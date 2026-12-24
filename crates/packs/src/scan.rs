//! A simple scan of a pack's text for what might be private, for the
//! preview before publishing. It finds patterns, not meaning: names, for
//! one, can't be found this way, and the preview says so.

use crate::Pack;
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingKind {
    Email,
    Phone,
    /// A web address carrying what looks like a key or token.
    TokenLink,
    Iban,
    Handle,
    /// A path on a computer (`/Users/…`, `C:\…`, `~/…`, `file:`).
    LocalPath,
}

impl FindingKind {
    pub fn label(self) -> &'static str {
        match self {
            FindingKind::Email => "an email address",
            FindingKind::Phone => "a phone number",
            FindingKind::TokenLink => "a link with a key or token in it",
            FindingKind::Iban => "a bank account number",
            FindingKind::Handle => "a username",
            FindingKind::LocalPath => "a path on a computer",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// The note's key (`p3`), or `"pack"` for the title, description and
    /// tags.
    pub key: String,
    /// The line in the note's Markdown, from 1 (0: the note's title, or
    /// the pack's own text).
    pub line: usize,
    pub kind: FindingKind,
    /// What was found, as written.
    pub text: String,
}

fn patterns() -> &'static [(FindingKind, Regex)] {
    static P: OnceLock<Vec<(FindingKind, Regex)>> = OnceLock::new();
    P.get_or_init(|| {
        let r = |s: &str| Regex::new(s).expect("scan pattern");
        vec![
            (FindingKind::Email, r(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b")),
            (FindingKind::TokenLink, r(r"(?i)https?://\S*[?&#](?:token|key|api_?key|access_token|auth|sig|signature|secret|password|pwd|session|code)=[^\s&)]+")),
            (FindingKind::TokenLink, r(r"https?://\S*[A-Za-z0-9_-]{32,}")),
            (FindingKind::Iban, r(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){3,7}(?: ?[A-Z0-9]{1,3})?\b")),
            // Phone numbers: +31 6 1234 5678, 06-12345678, (020) 123 4567.
            (FindingKind::Phone, r(r"(?:\+\d{1,3}[\s.-]?)?(?:\(\d{1,4}\)[\s.-]?)?\d{2,4}(?:[\s.-]?\d{2,4}){2,4}")),
            (FindingKind::Handle, r(r"(?:^|[\s(])@[A-Za-z0-9_]{2,30}\b")),
            (FindingKind::LocalPath, r(r#"(?i)(?:file://\S+|(?:^|[\s(\["'])(?:/Users/|/home/|~/|[A-Z]:\\)\S+)"#)),
        ]
    })
}

/// How many digits `s` has: a phone number has 8 to 15.
fn digits(s: &str) -> usize {
    s.chars().filter(char::is_ascii_digit).count()
}

/// `2026-12-20…`: a date.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[5..7].iter().all(u8::is_ascii_digit) && b[7] == b'-' && b[8..10].iter().all(u8::is_ascii_digit)
}

fn scan_text(key: &str, line: usize, s: &str, out: &mut Vec<Finding>) {
    let mut taken: Vec<std::ops::Range<usize>> = Vec::new();
    for (kind, re) in patterns() {
        for m in re.find_iter(s) {
            let r = m.range();
            if taken.iter().any(|t| t.start < r.end && r.start < t.end) {
                continue;
            }
            let text = m.as_str().trim_start_matches([' ', '\t', '(', '[', '"', '\'']).to_string();
            if *kind == FindingKind::Phone && !(8..=15).contains(&digits(&text)) {
                continue;
            }
            // A date or a time isn't a phone number.
            if *kind == FindingKind::Phone && is_date(&text) {
                continue;
            }
            // Nor digits inside a word: a picture's hash name
            // (`…8d04406483986e…`), an id.
            let glued = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if *kind == FindingKind::Phone && (glued(s[..r.start].chars().next_back()) || glued(s[r.end..].chars().next())) {
                continue;
            }
            taken.push(r);
            out.push(Finding { key: key.to_string(), line, kind: *kind, text });
        }
    }
}

/// What might be private in `pack`: its title, description and tags,
/// and every line of every note.
pub fn scan(pack: &Pack) -> Vec<Finding> {
    let mut out = Vec::new();
    let m = &pack.manifest.meta;
    for s in [&m.title, &m.description].into_iter().chain(m.tags.iter()).chain(m.exam.iter()) {
        scan_text("pack", 0, s, &mut out);
    }
    for (n, md) in pack.manifest.notes.iter().zip(&pack.notes) {
        scan_text(&n.key, 0, &n.title, &mut out);
        for (i, line) in md.lines().enumerate() {
            scan_text(&n.key, i + 1, line, &mut out);
        }
    }
    out
}
