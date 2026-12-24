//! Public packs on the server, for the apps (`public-notes.md` §5,
//! `packs-in-the-apps.md` §2): search, a pack's facts, download, publish,
//! unpublish and report.
//!
//! Same address rules as the sync transport (`client::base`): HTTPS, and
//! plain http only on this machine and the local network. Redirects are
//! never followed. Every answer is checked before it's returned: ids,
//! text lengths, sizes. A zip is checked here only for size; the caller
//! reads it with `Pack::from_zip` and compares its hash with `sha256`.
//!
//! Nothing here keeps a token: each call that needs one is given it.
//! Blocking: call it off the app's main thread, with no lock held.

use learning_skills_requests::Fetch as _;
use crate::client::{base, segment, trusting};
use crate::{PROTOCOL, PROTOCOL_HEADER};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

/// The largest zip a pack may be. Kept equal to `learning_skills_packs`'s
/// by a test (this crate doesn't depend on that one).
pub const MAX_ZIP_BYTES: u64 = 124 * 1024 * 1024;
/// Text limits, in characters, as `learning_skills_packs` has them.
pub const MAX_TITLE: usize = 300;
pub const MAX_DESCRIPTION: usize = 500;
pub const MAX_AUTHOR: usize = 60;
pub const MAX_EXAM: usize = 100;
pub const MAX_NOTES: usize = 2000;
/// Short fields: a subject, a language, a licence, a tag, a note's key.
const MAX_SHORT: usize = 60;
/// The first notes' text in a pack's facts.
const MAX_FIRST_NOTES_BYTES: usize = 2 * 1024 * 1024;

/// What can go wrong, as the screens tell it apart.
#[derive(Clone, Debug, PartialEq)]
pub enum PackError {
    /// No answer: no network, no DNS, nothing listening.
    Offline,
    /// The server is taking all the uploads it can (503 `busy`).
    Busy,
    /// Too many requests, or the server's own trouble: try again later.
    RetryLater,
    /// Not signed in, or the token isn't good any more (401).
    SignedOut,
    /// A limit of the account; `which` is `per_day`, `packs` or `bytes`.
    Limit { which: String, message: String },
    /// The server found something private (400 `private_data`).
    PrivateData(String),
    /// The pack isn't the one that was previewed (409 `changed`).
    Changed,
    /// A display name is needed, or this one can't be used.
    DisplayName(String),
    /// Only its author may do that (403 `not_yours`).
    NotYours(String),
    /// Removed by its author (410).
    Gone(String),
    NotFound,
    /// Bigger than an upload may be (413).
    TooBig(String),
    /// Any other refusal: the server's `error` code (empty if it sent
    /// none) and its words.
    Refused { code: String, message: String },
    /// An answer that breaks the rules; nothing of it is used.
    BadAnswer(String),
    /// An address this client won't use.
    BadAddress(String),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackError::Offline => write!(f, "can't reach the server"),
            PackError::Busy => write!(f, "the server is busy"),
            PackError::RetryLater => write!(f, "try again later"),
            PackError::SignedOut => write!(f, "sign in again"),
            PackError::Changed => write!(f, "the pack changed after its preview"),
            PackError::NotFound => write!(f, "no such pack"),
            PackError::Limit { message: m, .. }
            | PackError::PrivateData(m)
            | PackError::DisplayName(m)
            | PackError::NotYours(m)
            | PackError::Gone(m)
            | PackError::TooBig(m)
            | PackError::Refused { message: m, .. }
            | PackError::BadAnswer(m)
            | PackError::BadAddress(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PackError {}

/// How results are ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    /// By how well they match (newest first with no words).
    #[default]
    Best,
    Downloads,
    Newest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    pub text: String,
    pub subject: Option<String>,
    pub sort: Sort,
    /// From 1.
    pub page: u32,
}

impl Default for Search {
    fn default() -> Search {
        Search { text: String::new(), subject: None, sort: Sort::Best, page: 1 }
    }
}

/// A result row.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub description: String,
    pub subject: String,
    pub exam: Option<String>,
    pub language: String,
    pub author: String,
    pub licence: String,
    pub version: u32,
    /// Unix seconds.
    pub updated_at: i64,
    pub downloads: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub packs: Vec<Summary>,
    pub page: u32,
    /// More on the next page.
    pub more: bool,
}

/// One of the signed-in account's own packs (My packs).
#[derive(Clone, Debug, PartialEq)]
pub struct MyPack {
    pub id: String,
    pub title: String,
    pub version: u32,
    /// Unix seconds.
    pub created_at: i64,
    pub updated_at: i64,
    /// In search; until `listed_from`, it works only by its link.
    pub listed: bool,
    pub listed_from: i64,
    pub downloads: u64,
    /// Of the latest version.
    pub downloads_latest: u64,
}

/// A note in a pack's tree.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteRef {
    pub key: String,
    pub parent: Option<String>,
    pub title: String,
}

/// One of the first notes, with its text, for a preview before download.
#[derive(Clone, Debug, PartialEq)]
pub struct FirstNote {
    pub key: String,
    pub title: String,
    pub markdown: String,
}

/// A pack's facts (its latest version).
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub id: String,
    pub version: u32,
    pub versions: Vec<u32>,
    pub title: String,
    pub description: String,
    pub subject: String,
    pub exam: Option<String>,
    pub language: String,
    pub tags: Vec<String>,
    pub licence: String,
    pub author: String,
    /// The pack's own hash (its manifest's), 64 hex digits.
    pub sha256: String,
    pub bytes: u64,
    pub pictures: u32,
    pub notes: Vec<NoteRef>,
    pub first_notes: Vec<FirstNote>,
    pub downloads: u64,
    pub created_at: i64,
    pub updated_at: i64,
    /// Found by search (false while link-only).
    pub listed: bool,
    /// Downloads by version: only for its author.
    pub downloads_by_version: Option<BTreeMap<u32, u64>>,
}

/// A downloaded zip, its size checked. Read it with `Pack::from_zip` and
/// check that its hash is `sha256` before showing or importing it.
#[derive(Clone, PartialEq)]
pub struct Downloaded {
    pub zip: Vec<u8>,
    pub version: u32,
    pub sha256: String,
}

impl std::fmt::Debug for Downloaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Downloaded {{ {} bytes, version {}, sha256 {} }}", self.zip.len(), self.version, self.sha256)
    }
}

/// What publishing made.
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    pub id: String,
    pub version: u32,
    pub sha256: String,
}

/// The pack calls the screens make; `HttpPacks` speaks them to the
/// server, and tests put a fake in its place.
pub trait PacksApi: Send + Sync {
    fn search(&self, s: &Search) -> Result<Found, PackError>;
    fn detail(&self, id: &str, token: Option<&str>) -> Result<Detail, PackError>;
    fn download(&self, id: &str, version: u32, token: Option<&str>) -> Result<Downloaded, PackError>;
    fn publish(&self, token: &str, into: Option<&str>, zip: &[u8], sha256: &str) -> Result<Published, PackError>;
    fn unpublish(&self, token: &str, id: &str) -> Result<(), PackError>;
    fn mine(&self, token: &str) -> Result<Vec<MyPack>, PackError>;
    fn report(&self, id: &str, reason: &str, email: &str, what: &str) -> Result<(), PackError>;
}

impl PacksApi for HttpPacks {
    fn search(&self, s: &Search) -> Result<Found, PackError> {
        HttpPacks::search(self, s)
    }
    fn detail(&self, id: &str, token: Option<&str>) -> Result<Detail, PackError> {
        HttpPacks::detail(self, id, token)
    }
    fn download(&self, id: &str, version: u32, token: Option<&str>) -> Result<Downloaded, PackError> {
        HttpPacks::download(self, id, version, token)
    }
    fn publish(&self, token: &str, into: Option<&str>, zip: &[u8], sha256: &str) -> Result<Published, PackError> {
        HttpPacks::publish(self, token, into, zip, sha256)
    }
    fn unpublish(&self, token: &str, id: &str) -> Result<(), PackError> {
        HttpPacks::unpublish(self, token, id)
    }
    fn mine(&self, token: &str) -> Result<Vec<MyPack>, PackError> {
        HttpPacks::mine(self, token)
    }
    fn report(&self, id: &str, reason: &str, email: &str, what: &str) -> Result<(), PackError> {
        HttpPacks::report(self, id, reason, email, what)
    }
}

pub struct HttpPacks {
    base: Result<String, PackError>,
    agent: ureq::Agent,
}

fn agent(tls: Option<&Arc<rustls::ClientConfig>>) -> ureq::Agent {
    let b = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        // Per read and write: a stalled transfer ends, a slow one doesn't.
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(30));
    match tls {
        Some(c) => b.tls_config(c.clone()),
        None => b,
    }
    .build()
}

impl HttpPacks {
    /// The server at `addr`, trusting Mozilla's roots.
    pub fn new(addr: &str) -> HttpPacks {
        HttpPacks { base: base(addr).map_err(|e| PackError::BadAddress(e.to_string())), agent: agent(None) }
    }

    /// The same, trusting only the certificate `der` (DER).
    pub fn with_trusted_certificate(addr: &str, der: &[u8]) -> HttpPacks {
        match trusting(der) {
            Ok(tls) => HttpPacks { base: base(addr).map_err(|e| PackError::BadAddress(e.to_string())), agent: agent(Some(&tls)) },
            Err(e) => HttpPacks { base: Err(PackError::BadAddress(e.to_string())), agent: agent(None) },
        }
    }

    fn request(&self, method: &str, path: &str, token: Option<&str>) -> Result<ureq::Request, PackError> {
        let url = format!("{}{path}", self.base.clone()?);
        let r = self.agent.request(method, &url).set(PROTOCOL_HEADER, &PROTOCOL.to_string());
        Ok(match token {
            Some(t) => r.set("Authorization", &format!("Bearer {t}")),
            None => r,
        })
    }

    /// Packs matching `s`, for anyone.
    pub fn search(&self, s: &Search) -> Result<Found, PackError> {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        if !s.text.trim().is_empty() {
            q.append_pair("q", s.text.trim());
        }
        if let Some(subject) = &s.subject {
            q.append_pair("subject", subject);
        }
        q.append_pair("sort", match s.sort {
            Sort::Best => "best",
            Sort::Downloads => "downloads",
            Sort::Newest => "newest",
        });
        q.append_pair("page", &s.page.max(1).to_string());
        let v = json(self.request("GET", &format!("/v1/packs?{}", q.finish()), None)?.fetch())?;
        let rows = v.get("packs").and_then(Value::as_array).ok_or_else(|| bad("no list of packs"))?;
        let packs = rows.iter().map(summary).collect::<Result<Vec<_>, _>>()?;
        Ok(Found { packs, page: number(&v, "page")?, more: v.get("more").and_then(Value::as_bool).unwrap_or(false) })
    }

    /// A pack's facts. With the author's token, its downloads by version.
    pub fn detail(&self, id: &str, token: Option<&str>) -> Result<Detail, PackError> {
        check_id(id)?;
        let v = json(self.request("GET", &format!("/v1/packs/{}", segment(id)), token)?.fetch())?;
        detail(&v, id)
    }

    /// Version `version` of pack `id`. With a token, it counts as that
    /// account's download (once).
    pub fn download(&self, id: &str, version: u32, token: Option<&str>) -> Result<Downloaded, PackError> {
        check_id(id)?;
        if version == 0 {
            return Err(PackError::NotFound);
        }
        let r = self.request("GET", &format!("/v1/packs/{}/v/{version}.zip", segment(id)), token)?.fetch().map_err(error_of)?;
        let sha256 = r.header("x-pack-sha256").unwrap_or_default().to_ascii_lowercase();
        if !is_sha(&sha256) {
            return Err(bad("a download without its pack's hash"));
        }
        let zip = read_capped(r, MAX_ZIP_BYTES)?;
        Ok(Downloaded { zip, version, sha256 })
    }

    /// Publish `zip` (whose pack hash is `sha256`, the one previewed): a
    /// new pack, or a new version of pack `into`.
    pub fn publish(&self, token: &str, into: Option<&str>, zip: &[u8], sha256: &str) -> Result<Published, PackError> {
        if token.is_empty() {
            return Err(PackError::SignedOut);
        }
        if zip.len() as u64 > MAX_ZIP_BYTES {
            return Err(PackError::TooBig("this pack is bigger than an upload may be".into()));
        }
        let path = match into {
            Some(id) => {
                check_id(id)?;
                format!("/v1/packs/{}/versions", segment(id))
            }
            None => "/v1/packs".into(),
        };
        let r = self
            .request("POST", &path, Some(token))?
            .set("Content-Type", "application/zip")
            .set("x-pack-sha256", sha256)
            .fetch_bytes(zip);
        let v = json(r)?;
        let p = Published { id: text(&v, "id", 35)?, version: number(&v, "version")?, sha256: text(&v, "sha256", 64)?.to_ascii_lowercase() };
        check_id(&p.id).map_err(|_| bad("a bad pack id"))?;
        if !is_sha(&p.sha256) {
            return Err(bad("a bad hash"));
        }
        Ok(p)
    }

    /// Unpublish pack `id`: only its author.
    pub fn unpublish(&self, token: &str, id: &str) -> Result<(), PackError> {
        if token.is_empty() {
            return Err(PackError::SignedOut);
        }
        check_id(id)?;
        json(self.request("DELETE", &format!("/v1/packs/{}", segment(id)), Some(token))?.fetch())?;
        Ok(())
    }

    /// The account's own packs, the latest change first.
    pub fn mine(&self, token: &str) -> Result<Vec<MyPack>, PackError> {
        if token.is_empty() {
            return Err(PackError::SignedOut);
        }
        let v = json(self.request("GET", "/v1/packs?mine=1", Some(token))?.fetch())?;
        let rows = v.get("packs").and_then(Value::as_array).ok_or_else(|| bad("no list of packs"))?;
        if rows.len() > MAX_MINE {
            return Err(bad("more packs than an account may have"));
        }
        rows.iter().map(my_pack).collect()
    }

    /// Report pack `id` (no account): a reason from the server's list, an
    /// email for the answer, and what's wrong.
    pub fn report(&self, id: &str, reason: &str, email: &str, what: &str) -> Result<(), PackError> {
        check_id(id)?;
        json(self.request("POST", &format!("/v1/packs/{}/report", segment(id)), None)?.fetch_json(json!({ "reason": reason, "email": email, "text": what })))?;
        Ok(())
    }
}

fn bad(what: &str) -> PackError {
    PackError::BadAnswer(format!("the server's answer had {what}"))
}

/// A pack id: `pk_` and 32 lower-case hex digits. Anything else is no
/// pack, and is never put in a path.
fn check_id(id: &str) -> Result<(), PackError> {
    if learning_skills_packs::is_pack_id(id) { Ok(()) } else { Err(PackError::NotFound) }
}

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An error answer (`{error, message, limit}`) as a `PackError`.
fn error_of(e: ureq::Error) -> PackError {
    match e {
        ureq::Error::Transport(_) => PackError::Offline,
        ureq::Error::Status(code, resp) => {
            // Error bodies are small; a big one isn't read.
            let body: Value = read_capped(resp, 64 * 1024).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
            let field = |k: &str| body.get(k).and_then(Value::as_str).map(|s| capped(s, MAX_DESCRIPTION * 2));
            let msg = field("message").unwrap_or_else(|| format!("the server said no ({code})"));
            match (code, field("error").as_deref()) {
                (401, _) => PackError::SignedOut,
                (503, Some("busy")) => PackError::Busy,
                (_, Some("pack_limit")) => PackError::Limit { which: field("limit").unwrap_or_default(), message: msg },
                (_, Some("private_data")) => PackError::PrivateData(msg),
                (409, Some("changed")) => PackError::Changed,
                (_, Some("display_name")) => PackError::DisplayName(msg),
                (403, Some("not_yours")) => PackError::NotYours(msg),
                (410, _) => PackError::Gone(msg),
                (404, _) => PackError::NotFound,
                (413, _) => PackError::TooBig(msg),
                (429 | 500..=599, _) => PackError::RetryLater,
                (_, code) => PackError::Refused { code: code.unwrap_or_default().to_string(), message: msg },
            }
        }
    }
}

/// `s` cut to at most `max` characters.
fn capped(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// A body of at most `max` bytes, or a bad answer: refused on its
/// Content-Length before reading, and while reading if it says nothing.
fn read_capped(r: ureq::Response, max: u64) -> Result<Vec<u8>, PackError> {
    if r.header("Content-Length").and_then(|n| n.trim().parse::<u64>().ok()).is_some_and(|n| n > max) {
        return Err(bad("more bytes than a pack may be"));
    }
    let mut out = Vec::new();
    r.into_reader().take(max + 1).read_to_end(&mut out).map_err(|_| PackError::Offline)?;
    if out.len() as u64 > max {
        return Err(bad("more bytes than a pack may be"));
    }
    Ok(out)
}

/// A JSON answer, or the error it is.
fn json(r: Result<ureq::Response, ureq::Error>) -> Result<Value, PackError> {
    let body = read_capped(r.map_err(error_of)?, 8 * 1024 * 1024)?;
    serde_json::from_slice(&body).map_err(|_| bad("something that isn't JSON"))
}

/// Text field `k`, at most `max` characters, no control characters but
/// new lines and tabs.
fn text(v: &Value, k: &str, max: usize) -> Result<String, PackError> {
    let s = v.get(k).and_then(Value::as_str).ok_or_else(|| bad(&format!("no {k}")))?;
    if s.chars().count() > max || s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(bad(&format!("a {k} that's too long or not text")));
    }
    Ok(s.to_string())
}

fn optional_text(v: &Value, k: &str, max: usize) -> Result<Option<String>, PackError> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => text(v, k, max).map(Some),
    }
}

fn number<T: TryFrom<u64>>(v: &Value, k: &str) -> Result<T, PackError> {
    v.get(k).and_then(Value::as_u64).and_then(|n| T::try_from(n).ok()).ok_or_else(|| bad(&format!("no {k}")))
}

fn time(v: &Value, k: &str) -> Result<i64, PackError> {
    v.get(k).and_then(Value::as_i64).ok_or_else(|| bad(&format!("no {k}")))
}

fn summary(v: &Value) -> Result<Summary, PackError> {
    let id = text(v, "id", 35)?;
    check_id(&id).map_err(|_| bad("a bad pack id"))?;
    Ok(Summary {
        id,
        title: text(v, "title", MAX_TITLE)?,
        description: text(v, "description", MAX_DESCRIPTION)?,
        subject: text(v, "subject", MAX_SHORT)?,
        exam: optional_text(v, "exam", MAX_EXAM)?,
        language: text(v, "language", MAX_SHORT)?,
        author: text(v, "author", MAX_AUTHOR)?,
        licence: text(v, "licence", MAX_SHORT)?,
        version: number(v, "version")?,
        updated_at: time(v, "updated_at")?,
        downloads: number(v, "downloads")?,
    })
}

/// More than any account may publish (the server's limit is far lower).
const MAX_MINE: usize = 1000;

fn my_pack(v: &Value) -> Result<MyPack, PackError> {
    let id = text(v, "id", 35)?;
    check_id(&id).map_err(|_| bad("a bad pack id"))?;
    Ok(MyPack {
        id,
        title: text(v, "title", MAX_TITLE)?,
        version: number(v, "version")?,
        created_at: time(v, "created_at")?,
        updated_at: time(v, "updated_at")?,
        listed: v.get("listed").and_then(Value::as_bool).ok_or_else(|| bad("no listed"))?,
        listed_from: time(v, "listed_from")?,
        downloads: number(v, "downloads")?,
        downloads_latest: number(v, "downloads_latest")?,
    })
}

fn detail(v: &Value, asked: &str) -> Result<Detail, PackError> {
    let id = text(v, "id", 35)?;
    if id != asked {
        return Err(bad("another pack"));
    }
    let list = |k: &str| v.get(k).and_then(Value::as_array).ok_or_else(|| bad(&format!("no {k}")));
    let notes = list("notes")?;
    if notes.len() > MAX_NOTES {
        return Err(bad("too many notes"));
    }
    let notes = notes
        .iter()
        .map(|n| Ok(NoteRef { key: text(n, "key", MAX_SHORT)?, parent: optional_text(n, "parent", MAX_SHORT)?, title: text(n, "title", MAX_TITLE)? }))
        .collect::<Result<Vec<_>, PackError>>()?;
    let mut first_bytes = 0usize;
    let first_notes = list("first_notes")?
        .iter()
        .map(|n| {
            let markdown = text(n, "markdown", MAX_FIRST_NOTES_BYTES)?;
            first_bytes += markdown.len();
            if first_bytes > MAX_FIRST_NOTES_BYTES {
                return Err(bad("too much text"));
            }
            Ok(FirstNote { key: text(n, "key", MAX_SHORT)?, title: text(n, "title", MAX_TITLE)?, markdown })
        })
        .collect::<Result<Vec<_>, PackError>>()?;
    let tags = list("tags")?
        .iter()
        .take(16)
        .map(|t| t.as_str().filter(|t| t.chars().count() <= MAX_SHORT).map(str::to_string).ok_or_else(|| bad("a bad tag")))
        .collect::<Result<Vec<_>, _>>()?;
    let versions = list("versions")?.iter().map(|n| n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad("a bad version"))).collect::<Result<Vec<_>, _>>()?;
    let sha256 = text(v, "sha256", 64)?.to_ascii_lowercase();
    if !is_sha(&sha256) {
        return Err(bad("a bad hash"));
    }
    let bytes: u64 = number(v, "bytes")?;
    if bytes > MAX_ZIP_BYTES {
        return Err(bad("more bytes than a pack may be"));
    }
    let downloads_by_version = match v.get("downloads_by_version") {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(
            m.iter()
                .map(|(k, n)| Ok((k.parse::<u32>().map_err(|_| bad("a bad version"))?, n.as_u64().ok_or_else(|| bad("a bad count"))?)))
                .collect::<Result<BTreeMap<_, _>, PackError>>()?,
        ),
        Some(_) => return Err(bad("bad downloads")),
    };
    Ok(Detail {
        id,
        version: number(v, "version")?,
        versions,
        title: text(v, "title", MAX_TITLE)?,
        description: text(v, "description", MAX_DESCRIPTION)?,
        subject: text(v, "subject", MAX_SHORT)?,
        exam: optional_text(v, "exam", MAX_EXAM)?,
        language: text(v, "language", MAX_SHORT)?,
        tags,
        licence: text(v, "licence", MAX_SHORT)?,
        author: text(v, "author", MAX_AUTHOR)?,
        sha256,
        bytes,
        pictures: number(v, "pictures")?,
        notes,
        first_notes,
        downloads: number(v, "downloads")?,
        created_at: time(v, "created_at")?,
        updated_at: time(v, "updated_at")?,
        listed: v.get("listed").and_then(Value::as_bool).unwrap_or(false),
        downloads_by_version,
    })
}

#[cfg(test)]
mod id_tests {
    use super::*;

    /// A bad id never reaches the network: refused as no pack, before any
    /// call (the address here would fail as Offline if one were made).
    #[test]
    fn the_client_asks_for_no_pack_whose_id_is_not_the_servers_form() {
        let api = HttpPacks::new("https://packs.invalid");
        let good = "pk_0123456789abcdef0123456789abcdef";
        assert_ne!(api.detail(good, None), Err(PackError::NotFound), "a good id is asked for");
        for bad in ["", "pk_", "pk_0123456789ABCDEF0123456789ABCDEF", "PK_0123456789abcdef0123456789abcdef", "pk_0123456789abcdef0123456789abcde", "pk_../../etc/passwd"] {
            assert_eq!(api.detail(bad, None), Err(PackError::NotFound), "{bad:?}");
            assert_eq!(api.download(bad, 1, None).map(|_| ()), Err(PackError::NotFound), "{bad:?}");
        }
    }
}
