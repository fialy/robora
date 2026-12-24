//! The pairing link the Mac shows as a QR code (docs/design/hub-tls.md §2):
//!
//! `robora://pair?v=1&h=<hub id>&n=<name>&a=<host:port>&s=<secret>&f=<pin>&e=<expires>`
//!
//! A device that reads one connects over TLS to `a`, pinned to `f`, before
//! it sends anything, then proves it holds the one-time secret `s`. Every
//! field is checked here, at the boundary, before any of it is used; a
//! link that isn't exactly this shape is refused, and nothing else in a
//! QR code is ever followed.

use crate::Pin;
use base64::Engine as _;

/// The whole link, at most: anything longer is refused unread.
pub const MAX_LINK_BYTES: usize = 512;
/// How long a link is good for on the Mac (the Mac decides).
pub const LINK_TTL_SECS: u64 = 5 * 60;
/// A device's clock may be this far behind the Mac's: it says "expired"
/// only past it. The Mac's own check is the one that counts.
pub const CLOCK_SLACK_SECS: u64 = 60;
/// An expiry further ahead than this is not a real link.
const MAX_AHEAD_SECS: u64 = 10 * 60;

#[derive(Clone, PartialEq, Eq)]
pub struct PairLink {
    /// The hub's id (Bonjour TXT `hub`), a UUID.
    pub hub_id: String,
    /// The Mac's name: shown, never trusted.
    pub name: String,
    /// The Mac's address and TLS port, on the local network.
    pub host: String,
    pub port: u16,
    /// 128 bits, good once.
    pub secret: [u8; 16],
    /// The Mac's key.
    pub pin: Pin,
    /// Unix seconds; only for the device's "expired" message.
    pub expires: u64,
}

/// Never shows the secret.
impl std::fmt::Debug for PairLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairLink")
            .field("hub_id", &self.hub_id)
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("pin", &self.pin)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Not a Robora pairing link at all (another app's code, a web address).
    NotOurs,
    /// A later version of the link: this app needs an update.
    Newer,
    /// Ours, but this field is missing or wrong.
    Bad(&'static str),
    /// Past its expiry (and the slack).
    Expired,
}

/// An expired (or used) pairing code, in the words every app shows: the
/// engine's and the FFI's `CodeExpired` say this too.
pub const EXPIRED: &str = "This code has expired. Show a new code on your Mac, then try again.";

impl std::fmt::Display for LinkError {
    // Approved (ui-researcher-ios and the researcher, 2026-12-20). "Try
    // again", not "scan again": a pasted link meets these too. "Show a new
    // code", not "choose New Code": the 6-digit flow has no such button
    // (the QR sheet's words can name it once it ships).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::NotOurs => write!(f, "This isn't a Robora pairing code."),
            LinkError::Newer => write!(f, "This pairing code is from a newer version. Update Robora on this device."),
            LinkError::Bad(_) => write!(f, "This pairing code can't be read. Show a new code on your Mac, then try again."),
            LinkError::Expired => f.write_str(EXPIRED),
        }
    }
}

impl std::error::Error for LinkError {}

pub(crate) fn secret_text(secret: &[u8; 16]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(secret)
}

/// Exactly `len` characters of unpadded base64url, in its one spelling.
fn base64url<const N: usize>(s: &str, len: usize) -> Option<[u8; N]> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let bytes: [u8; N] = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s).ok()?.try_into().ok()?;
    (base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes) == s).then_some(bytes)
}

pub(crate) fn secret_of(s: &str) -> Option<[u8; 16]> {
    base64url::<16>(s, 22)
}

/// The upgrade's nonce: 32 bytes, 43 characters.
pub(crate) fn nonce_of(s: &str) -> Option<[u8; 32]> {
    base64url::<32>(s, 43)
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// Shown on the phone: no control or direction-changing characters.
fn is_shown_safely(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// `host:port` on this machine or the local network, as plain hub
/// addresses are (`client::base`): the host and the port, apart.
fn local_address(a: &str) -> Option<(String, u16)> {
    let (host, port) = a.rsplit_once(':')?;
    if host.is_empty() || port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
    // A bare host:port is http only when it's local.
    let base = crate::client::base(a).ok()?;
    base.starts_with("http://").then(|| (host.to_string(), port))
}

impl PairLink {
    /// Read a link (from a QR code or pasted), `now` in unix seconds.
    pub fn parse(link: &str, now: u64) -> Result<PairLink, LinkError> {
        // Measured as given, before anything is trimmed or read.
        if link.len() > MAX_LINK_BYTES {
            return Err(LinkError::NotOurs);
        }
        let link = link.trim();
        const HEAD: &str = "robora://pair?";
        if !link.get(..HEAD.len()).is_some_and(|p| p.eq_ignore_ascii_case(HEAD)) {
            return Err(LinkError::NotOurs);
        }
        let query = &link[HEAD.len()..];
        if query.contains('#') {
            return Err(LinkError::Bad("link"));
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if fields.iter().any(|(seen, _)| *seen == k) {
                return Err(LinkError::Bad("link"));
            }
            fields.push((k.into_owned(), v.into_owned()));
        }
        let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
        match get("v") {
            Some("1") => {}
            Some(v) if !v.is_empty() && v.len() <= 4 && v.bytes().all(|b| b.is_ascii_digit()) && !v.starts_with('0') => return Err(LinkError::Newer),
            _ => return Err(LinkError::Bad("v")),
        }
        if let Some((k, _)) = fields.iter().find(|(k, _)| !matches!(k.as_str(), "v" | "h" | "n" | "a" | "s" | "f" | "e")) {
            let _ = k;
            return Err(LinkError::Bad("link"));
        }
        let hub_id = get("h").filter(|h| is_uuid(h)).ok_or(LinkError::Bad("h"))?;
        // `form_urlencoded` turns bad UTF-8 into U+FFFD: refuse that too.
        let name = get("n").filter(|n| !n.is_empty() && n.len() <= 63 && !n.contains('\u{FFFD}') && n.chars().all(is_shown_safely)).ok_or(LinkError::Bad("n"))?;
        let (host, port) = get("a").and_then(local_address).ok_or(LinkError::Bad("a"))?;
        let secret = get("s").and_then(secret_of).ok_or(LinkError::Bad("s"))?;
        let pin = get("f").and_then(Pin::from_text).ok_or(LinkError::Bad("f"))?;
        let expires = get("e")
            .filter(|e| !e.is_empty() && e.len() <= 10 && e.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|e| e.parse::<u64>().ok())
            .filter(|e| *e <= now + MAX_AHEAD_SECS)
            .ok_or(LinkError::Bad("e"))?;
        if now > expires + CLOCK_SLACK_SECS {
            return Err(LinkError::Expired);
        }
        Ok(PairLink { hub_id: hub_id.to_string(), name: name.to_string(), host, port, secret, pin, expires })
    }

    /// The link, as the Mac shows it.
    pub fn to_link(&self) -> String {
        let name: String = url::form_urlencoded::byte_serialize(self.name.as_bytes()).collect();
        let addr: String = url::form_urlencoded::byte_serialize(format!("{}:{}", self.host, self.port).as_bytes()).collect();
        format!("robora://pair?v=1&h={}&n={name}&a={addr}&s={}&f={}&e={}", self.hub_id, secret_text(&self.secret), self.pin.to_text(), self.expires)
    }

    /// Seconds left by the device's clock (with the slack, so 0 means
    /// "expired" here, not necessarily on the Mac).
    pub fn seconds_left(&self, now: u64) -> u64 {
        (self.expires + CLOCK_SLACK_SECS).saturating_sub(now)
    }
}

#[cfg(test)]
#[path = "pairlink_tests.rs"]
mod tests;
