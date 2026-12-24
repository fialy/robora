//! Where each request a device sends begins and ends, for the front
//! (body-deadlines.md, the hub, step 2b): the front passes the bytes on
//! unchanged, but holds a request's head until it has all of it and has
//! checked it, so it knows how long the body is and when it must be in.
//!
//! What could make the front and the hub (tiny_http) disagree about where
//! a request ends is refused, before any of it reaches the hub: a length
//! and chunks both, two lengths or one that isn't a plain number, any
//! coding but `chunked`, a head over 16 KiB, a header name that isn't a
//! plain token, a header line folded onto the next, a lone CR or LF, a
//! bad chunk-size line, and any trailer field (the hub reads none).
//!
//! The front also tells the hub who sent each request: its own
//! `x-lsk-peer` line, right after the request line, holding the accepted
//! socket's address (the hub's limits for devices without a token are per
//! address). A device's own `x-lsk-peer` line is refused.

use std::time::{Duration, Instant};

/// A request's head, at most.
pub(crate) const HEAD_MAX: usize = 16 << 10;
/// The front's line naming the device that sent a request. The hub
/// trusts it because its own servers (tiny_http) listen on loopback only,
/// so it comes from the front, which refuses a device's own. A process on
/// the Mac could write it, but such a process can reach the hub anyway.
pub(crate) const PEER_HEADER: &str = "x-lsk-peer";
/// A chunk-size line (with any extension), at most.
const CHUNK_LINE_MAX: usize = 16;

/// How long a body may take: in all, `base`, plus a second for every
/// `bytes_per_sec` it says it has, at most `max`; one in chunks gets
/// `base`. And it must keep coming: at least `window_bytes` in each
/// `window`, or it's late then, whatever its total. A stalled device
/// holds a worker for a window, not for the total, so the total can let
/// the longest body (a 200 MiB recording) come at that rate over weak
/// Wi-Fi; it used to be at most 10 minutes, and cut such a recording
/// every round.
#[derive(Clone, Copy, Debug)]
pub struct BodyLimits {
    pub base: Duration,
    pub bytes_per_sec: u64,
    pub max: Duration,
    pub window: Duration,
    pub window_bytes: u64,
}

impl Default for BodyLimits {
    fn default() -> BodyLimits {
        let (base, bytes_per_sec) = (Duration::from_secs(30), 64 << 10);
        let max = base + Duration::from_secs(crate::MAX_ANNOUNCED_BODY / bytes_per_sec);
        BodyLimits { base, bytes_per_sec, max, window: Duration::from_secs(30), window_bytes: 64 << 10 }
    }
}

impl BodyLimits {
    pub fn deadline(&self, declared: Option<u64>) -> Duration {
        let extra = declared.map_or(0, |n| n / self.bytes_per_sec.max(1));
        (self.base + Duration::from_secs(extra)).min(self.max)
    }
}

/// Why a request was refused (the 400's message).
pub(crate) type Refusal = &'static str;

/// The refusal of a Content-Length over `MAX_ANNOUNCED_BODY`: a 413, not
/// a 400. The hub's server would set that much memory aside to throw the
/// body away (2^60 bytes aborted the app), and no route takes it.
pub(crate) const TOO_LONG: Refusal = "a body longer than any the hub takes";

#[derive(Debug)]
enum State {
    /// Between requests, or in a head: what's held so far.
    Head,
    /// A body of known length: what's left of it.
    Body(u64),
    /// A body in chunks.
    Chunks(Chunk),
}

#[derive(Debug)]
enum Chunk {
    /// The size line, as held so far.
    Size,
    /// A chunk's data: what's left of it.
    Data(u64),
    /// The CRLF after a chunk's data: how much of it has come.
    DataEnd(u8),
    /// The empty line after the last chunk (no trailer fields: the hub
    /// reads none, and would take them for a request of its own): how
    /// much of it has come.
    LastEnd(u8),
}

pub(crate) struct Framer {
    limits: BodyLimits,
    state: State,
    /// The head or chunk-size line held so far.
    held: Vec<u8>,
    /// The body's deadline in all, while one is coming.
    due: Option<Instant>,
    /// The end of its window now, and what came in it so far.
    window_due: Option<Instant>,
    window_got: u64,
    /// When the head now held began (its first byte).
    head_at: Option<Instant>,
    /// Who sent the requests (the accepted socket's peer), for the hub.
    peer: Option<std::net::IpAddr>,
}

impl Framer {
    pub(crate) fn new(limits: BodyLimits, peer: Option<std::net::IpAddr>) -> Framer {
        Framer { limits, state: State::Head, held: Vec::new(), due: None, window_due: None, window_got: 0, head_at: None, peer }
    }

    /// When the head held now began (`None`: none held).
    pub(crate) fn head_at(&self) -> Option<Instant> {
        self.head_at
    }

    /// When the body now coming is late (`None`: no body coming): at its
    /// total, or at its window's end if that comes first.
    pub(crate) fn due(&self) -> Option<Instant> {
        match (self.due, self.window_due) {
            (Some(d), Some(w)) => Some(d.min(w)),
            (d, w) => d.or(w),
        }
    }

    /// A request's head (or part of one) is held, not yet passed on.
    pub(crate) fn in_head(&self) -> bool {
        matches!(self.state, State::Head) && !self.held.is_empty()
    }

    /// Between requests, nothing of the next one yet.
    #[cfg(test)]
    pub(crate) fn between(&self) -> bool {
        matches!(self.state, State::Head) && self.held.is_empty()
    }

    /// `data` from the device, at `now`: the bytes to pass on to the hub
    /// now (all of them, in order, once checked), or why it's refused.
    pub(crate) fn feed(&mut self, mut data: &[u8], now: Instant) -> Result<Vec<u8>, Refusal> {
        let mut out = Vec::with_capacity(data.len());
        // The body's bytes in this data, for its window.
        let mut body = 0u64;
        while !data.is_empty() {
            match &mut self.state {
                State::Head => {
                    // Up to the end of the head, if it's in this data.
                    let from = self.held.len().saturating_sub(3);
                    let take = match find_end(&self.held[from..], data, b"\r\n\r\n") {
                        Some(k) => k,
                        None => data.len(),
                    };
                    if self.held.is_empty() && take > 0 {
                        self.head_at = Some(now);
                    }
                    self.held.extend_from_slice(&data[..take]);
                    data = &data[take..];
                    if self.held.len() > HEAD_MAX {
                        return Err("the request's head is over 16 KiB");
                    }
                    if !self.held.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    self.head_at = None;
                    let body = check_head(&self.held)?;
                    if let Some(ip) = self.peer {
                        // After the request line (the head's first CRLF).
                        let end = self.held.windows(2).position(|w| w == b"\r\n").map_or(0, |p| p + 2);
                        out.extend_from_slice(&self.held[..end]);
                        out.extend_from_slice(format!("{PEER_HEADER}: {}\r\n", ip.to_canonical()).as_bytes());
                        self.held.drain(..end);
                    }
                    out.append(&mut self.held);
                    match body {
                        Body::None => {}
                        Body::Length(0) => {}
                        Body::Length(n) => {
                            self.state = State::Body(n);
                            self.due = Some(now + self.limits.deadline(Some(n)));
                            (self.window_due, self.window_got) = (Some(now + self.limits.window), 0);
                        }
                        Body::Chunked => {
                            self.state = State::Chunks(Chunk::Size);
                            self.due = Some(now + self.limits.deadline(None));
                            (self.window_due, self.window_got) = (Some(now + self.limits.window), 0);
                        }
                    }
                }
                State::Body(left) => {
                    let k = (*left).min(data.len() as u64) as usize;
                    out.extend_from_slice(&data[..k]);
                    data = &data[k..];
                    *left -= k as u64;
                    body += k as u64;
                    if *left == 0 {
                        self.state = State::Head;
                        self.due = None;
                        self.window_due = None;
                    }
                }
                State::Chunks(Chunk::Size) => {
                    let take = find_end(&self.held, data, b"\r\n").unwrap_or(data.len());
                    self.held.extend_from_slice(&data[..take]);
                    data = &data[take..];
                    if self.held.len() > CHUNK_LINE_MAX + 2 {
                        return Err("a chunk-size line over 16 bytes");
                    }
                    // The hub ends the line at its first CR: none may come
                    // before the final CRLF, nor any LF.
                    let end = if self.held.ends_with(b"\r\n") {
                        self.held.len() - 2
                    } else if self.held.ends_with(b"\r") {
                        self.held.len() - 1
                    } else {
                        self.held.len()
                    };
                    if self.held[..end].iter().any(|&b| b == b'\r' || b == b'\n') {
                        return Err("a CR or LF inside a chunk-size line");
                    }
                    if !self.held.ends_with(b"\r\n") {
                        continue;
                    }
                    let size = chunk_size(&self.held[..self.held.len() - 2])?;
                    out.append(&mut self.held);
                    self.state = State::Chunks(if size == 0 { Chunk::LastEnd(0) } else { Chunk::Data(size) });
                }
                State::Chunks(Chunk::Data(left)) => {
                    let k = (*left).min(data.len() as u64) as usize;
                    out.extend_from_slice(&data[..k]);
                    data = &data[k..];
                    *left -= k as u64;
                    body += k as u64;
                    if *left == 0 {
                        self.state = State::Chunks(Chunk::DataEnd(0));
                    }
                }
                State::Chunks(Chunk::DataEnd(seen)) => {
                    let want = b"\r\n"[*seen as usize];
                    if data[0] != want {
                        return Err("a chunk's data is longer than its size");
                    }
                    out.push(data[0]);
                    data = &data[1..];
                    *seen += 1;
                    if *seen == 2 {
                        self.state = State::Chunks(Chunk::Size);
                    }
                }
                State::Chunks(Chunk::LastEnd(seen)) => {
                    if data[0] != b"\r\n"[*seen as usize] {
                        return Err("a trailer after the last chunk");
                    }
                    out.push(data[0]);
                    data = &data[1..];
                    *seen += 1;
                    if *seen == 2 {
                        self.state = State::Head;
                        self.due = None;
                        self.window_due = None;
                    }
                }
            }
        }
        // Enough in this window: the next one starts now.
        if self.window_due.is_some() {
            self.window_got += body;
            if self.window_got >= self.limits.window_bytes {
                (self.window_due, self.window_got) = (Some(now + self.limits.window), 0);
            }
        }
        Ok(out)
    }
}

/// How many bytes of `data` to take so that `held` + them ends with
/// `end` (`None`: it doesn't end in `data`).
fn find_end(held: &[u8], data: &[u8], end: &[u8]) -> Option<usize> {
    let mut window: Vec<u8> = held[held.len().saturating_sub(end.len() - 1)..].to_vec();
    let base = window.len();
    window.extend_from_slice(&data[..data.len().min(HEAD_MAX + end.len())]);
    window.windows(end.len()).position(|w| w == end).map(|p| p + end.len() - base)
}

enum Body {
    None,
    Length(u64),
    Chunked,
}

/// The head (with its final CRLFCRLF), checked: how its body is framed.
fn check_head(head: &[u8]) -> Result<Body, Refusal> {
    let lines = &head[..head.len() - 4];
    if lines.is_empty() || lines.starts_with(b"\r\n") {
        return Err("a request without a request line");
    }
    check_lines(lines)?;
    let text = std::str::from_utf8(lines).map_err(|_| "the request's head isn't text")?;
    let (mut length, mut coding) = (None::<u64>, None::<&str>);
    for line in text.split("\r\n").skip(1) {
        let (name, value) = field(line.as_bytes())?;
        let (name, value) = (std::str::from_utf8(name).unwrap_or_default(), std::str::from_utf8(value).unwrap_or_default());
        let value = value.trim_matches([' ', '\t']);
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return Err("two Content-Length headers");
            }
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err("a Content-Length that isn't a plain number");
            }
            let n: u64 = value.parse().map_err(|_| TOO_LONG)?;
            if n > crate::MAX_ANNOUNCED_BODY {
                return Err(TOO_LONG);
            }
            length = Some(n);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if coding.is_some() {
                return Err("two Transfer-Encoding headers");
            }
            coding = Some(value);
        } else if name.eq_ignore_ascii_case(PEER_HEADER) {
            return Err("an x-lsk-peer header: only the hub's front may send one");
        }
    }
    match (length, coding) {
        (Some(_), Some(_)) => Err("both Content-Length and Transfer-Encoding"),
        (None, Some(c)) if c.eq_ignore_ascii_case("chunked") => Ok(Body::Chunked),
        (None, Some(_)) => Err("a Transfer-Encoding other than chunked"),
        (Some(n), None) => Ok(Body::Length(n)),
        (None, None) => Ok(Body::None),
    }
}

/// A header line: its name, a token right up to the colon
/// (no space, tab or control byte: what the hub might trim and the front
/// not, or the other way), and its value.
fn field(line: &[u8]) -> Result<(&[u8], &[u8]), Refusal> {
    let Some(colon) = line.iter().position(|&b| b == b':') else { return Err("a header line without a name") };
    let name = &line[..colon];
    let token = |b: &u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b);
    if name.is_empty() || !name.iter().all(token) {
        return Err("a header name that isn't a plain token");
    }
    Ok((name, &line[colon + 1..]))
}

/// Lines end only in CRLF, and none is folded onto the one before.
fn check_lines(lines: &[u8]) -> Result<(), Refusal> {
    for (i, &b) in lines.iter().enumerate() {
        let cr_ok = b != b'\r' || lines.get(i + 1) == Some(&b'\n');
        let lf_ok = b != b'\n' || (i > 0 && lines[i - 1] == b'\r');
        if !cr_ok || !lf_ok {
            return Err("a lone CR or LF in the request's head");
        }
        if b == b'\n' && matches!(lines.get(i + 1), Some(b' ' | b'\t')) {
            return Err("a header line folded onto the next");
        }
    }
    if matches!(lines.first(), Some(b' ' | b'\t')) {
        return Err("a header line folded onto the next");
    }
    Ok(())
}

/// A chunk-size line (without its CRLF): hex, then any `;extension`.
fn chunk_size(line: &[u8]) -> Result<u64, Refusal> {
    let hex = line.split(|&b| b == b';').next().unwrap_or_default();
    if hex.is_empty() || hex.len() > 15 || !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err("a chunk-size line that isn't hex");
    }
    u64::from_str_radix(std::str::from_utf8(hex).unwrap_or("x"), 16).map_err(|_| "a chunk-size line that isn't hex")
}

#[cfg(test)]
#[path = "framer_tests.rs"]
mod tests;
