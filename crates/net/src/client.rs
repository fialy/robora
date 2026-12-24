//! The client side: `HttpTransport` (a `sync::Transport` over HTTP, for
//! phones through FFI, and the example CLI), plus `hello` and `pair`.
//!
//! HTTPS with rustls and Mozilla's roots. Plain http only to this machine
//! and the local network (the Mac's hub), see `base`. Redirects are never
//! followed, so the token and the notes go only where they were sent.

use learning_skills_requests::Fetch as _;
use crate::{PROTOCOL, PROTOCOL_HEADER};
use learning_skills_store::change::Change;
use learning_skills_store::assets;
use learning_skills_sync::{Fetched, PullResult, PushResult, Transport, TransportError};
use sha2::Digest;
use std::io::Read;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Duration;

fn builder(tls: Option<&Arc<rustls::ClientConfig>>) -> ureq::AgentBuilder {
    let b = ureq::AgentBuilder::new().redirects(0);
    match tls {
        Some(c) => b.tls_config(c.clone()),
        None => b,
    }
}

pub(crate) fn agent_with(tls: Option<&Arc<rustls::ClientConfig>>) -> ureq::Agent {
    builder(tls)
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .build()
}

fn agent() -> ureq::Agent {
    agent_with(None)
}

/// Where plain http is allowed: this machine and the local network
/// (private and link-local addresses, `localhost`, `.local` names from
/// Bonjour).
fn is_local(host: &url::Host<&str>) -> bool {
    fn v4(ip: Ipv4Addr) -> bool {
        ip.is_loopback() || ip.is_private() || ip.is_link_local()
    }
    fn v6(ip: Ipv6Addr) -> bool {
        let s = ip.segments()[0];
        ip.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80 || ip.to_ipv4_mapped().is_some_and(v4)
    }
    match host {
        url::Host::Ipv4(ip) => v4(*ip),
        url::Host::Ipv6(ip) => v6(*ip),
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || (d.ends_with(".local") && d.len() > ".local".len())
        }
    }
}

fn refuse(addr: &str, why: &str) -> TransportError {
    TransportError::Permanent(format!("can't use the address {addr:?}: {why}"))
}

/// The base URL for `addr`. A bare `host:port` (what Bonjour gives) is
/// `http://` on the local network and `https://` anywhere else; an
/// `https://` URL is kept; an `http://` URL is allowed only to the local
/// network. Anything else is refused before any connection.
pub(crate) fn base(addr: &str) -> Result<String, TransportError> {
    let a = addr.trim().trim_end_matches('/');
    let lower = a.to_ascii_lowercase();
    let (scheme, given) = if lower.starts_with("https://") {
        ("https", true)
    } else if a.starts_with("http://") {
        ("http", true)
    } else if a.contains("://") || lower.starts_with("http:") || lower.starts_with("https:") {
        return Err(refuse(addr, "only https:// (or http:// on the local network)"));
    } else {
        ("", false)
    };
    let rest = if given { &a[scheme.len() + 3..] } else { a };
    // Only a host and a port: no user, path, query or fragment.
    if rest.is_empty() || rest.contains(['@', '/', '?', '#', '\\']) || rest.chars().any(char::is_whitespace) {
        return Err(refuse(addr, "expected host:port or a URL with only a host and port"));
    }
    let parsed = url::Url::parse(&format!("http://{rest}")).map_err(|e| refuse(addr, &e.to_string()))?;
    let host = parsed.host().ok_or_else(|| refuse(addr, "no host"))?;
    let local = is_local(&host);
    let scheme = match scheme {
        "https" => "https",
        "http" if local => "http",
        "http" => return Err(refuse(addr, "plain http only on the local network; use https://")),
        _ if local => "http",
        _ => "https",
    };
    Ok(format!("{scheme}://{rest}"))
}

/// A config that trusts only `der` (a certificate in DER), for a server
/// whose certificate we know: a test certificate, later the Mac's own.
pub(crate) fn trusting(der: &[u8]) -> Result<Arc<rustls::ClientConfig>, TransportError> {
    let bad = |e: String| TransportError::Permanent(format!("bad trusted certificate: {e}"));
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(der.to_vec())).map_err(|e| bad(e.to_string()))?;
    // ring, as ureq itself uses for Mozilla's roots: it builds for iOS
    // with no extra tools. rustls 0.23.48 deprecated it only because ring
    // has no post-quantum key exchange; aws-lc-rs has, and needs cmake.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| bad(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

pub(crate) fn map_err(e: ureq::Error) -> TransportError {
    match e {
        ureq::Error::Status(code, resp) => {
            let retry = resp.header("Retry-After").and_then(|s| s.parse::<u64>().ok()).map(Duration::from_secs);
            // Its message, read within the same cap as any answer.
            let body = json_of(resp).unwrap_or(Value::Null);
            status_error(code, &body, retry)
        }
        ureq::Error::Transport(_) => TransportError::Offline,
    }
}

/// An error answer (`{error, message}`) as a `TransportError`. Protocol
/// 2's refusals (`401 signed_out`, `402 over_plan`, `409 moved`) are told
/// apart by their `error`; the Mac's hub sends none of them.
fn status_error(code: u16, body: &Value, retry: Option<Duration>) -> TransportError {
    let field = |k: &str| body.get(k).and_then(Value::as_str);
    let msg = field("message").map_or_else(|| format!("HTTP {code}"), str::to_string);
    match (code, field("error")) {
        (401, Some("signed_out")) => TransportError::SignedOut,
        (403, Some("closed_beta")) => TransportError::Permanent(msg),
        (401 | 403, _) => TransportError::Unauthorized,
        (402, _) => TransportError::OverPlan(msg),
        (409, Some("moved")) => match field("to") {
            Some(to) if !to.is_empty() => TransportError::Moved(to.to_string()),
            _ => TransportError::Permanent("the library moved, but the answer didn't say where".into()),
        },
        (426, _) => TransportError::UpgradeRequired,
        (413, _) => TransportError::TooBig(msg),
        (400, Some("not_a_picture")) => TransportError::Permanent(learning_skills_sync::files::REFUSED_NOT_A_PICTURE.into()),
        (400, Some("bad_hash")) => TransportError::Permanent(learning_skills_sync::files::REFUSED_CHANGED.into()),
        // The Mac's full disk: 507 (owner, 2026-12-22), or an older hub's
        // 500 "storage" in the words it lets out.
        (507, _) => TransportError::HubDiskFull(retry),
        (500, Some("storage")) if msg == learning_skills_sync::HUB_DISK_FULL => TransportError::HubDiskFull(retry),
        (429 | 500..=599, _) => TransportError::RetryLater(retry),
        _ => TransportError::Permanent(msg),
    }
}

/// An answer's JSON, read up to `MAX_ANSWER_BYTES`: a bigger one is a
/// bad answer, and none of it is used.
pub(crate) fn json_of(r: ureq::Response) -> Result<Value, TransportError> {
    let bad = |e: String| TransportError::Permanent(format!("bad answer: {e}"));
    let mut bytes = Vec::new();
    r.into_reader().take(crate::MAX_ANSWER_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| bad(e.to_string()))?;
    if bytes.len() > crate::MAX_ANSWER_BYTES {
        return Err(bad(format!("over {} MiB", crate::MAX_ANSWER_BYTES >> 20)));
    }
    serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hello {
    pub hub_id: String,
    pub name: String,
    pub protocol: u32,
    /// The hub's TLS port, if it has one (advertised, not trusted).
    pub tls_port: Option<u16>,
}

/// Check a hub found on the network (no pairing needed).
pub fn hello(addr: &str) -> Result<Hello, TransportError> {
    let r = agent().get(&format!("{}/v1/hello", base(addr)?)).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(map_err)?;
    let v = json_of(r)?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let tls_port = v.pointer("/tls/port").and_then(Value::as_u64).filter(|p| (1..=65535).contains(p)).map(|p| p as u16);
    Ok(Hello { hub_id: s("hub_id"), name: s("name"), protocol: v.get("protocol").and_then(Value::as_u64).unwrap_or(0) as u32, tls_port })
}

/// A device paired over HTTP, upgraded (hub-tls.md §5): the Mac's key,
/// its TLS port, and the device's new token.
#[derive(Clone, PartialEq)]
pub struct Upgraded {
    pub pin: crate::Pin,
    pub tls_port: u16,
    pub token: String,
}

impl std::fmt::Debug for Upgraded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upgraded").field("pin", &self.pin).field("tls_port", &self.tls_port).finish_non_exhaustive()
    }
}

/// The Mac's key couldn't be tied to the hub this device paired with.
pub const PIN_UNCONFIRMED: &str = "The Mac's key couldn't be confirmed, so nothing was sent. Pair again with the code on the Mac.";

/// Upgrade a device paired over HTTP to TLS, with no code to type
/// (hub-tls.md §5). `Ok(None)` if the hub has no TLS yet.
///
/// 1. `hello` over HTTP gives the TLS port.
/// 2. Over TLS, not pinned yet, the key seen is noted, and `/v1/pin`
///    asked with this device's id and a fresh nonce: **no token**. The hub
///    answers with a proof keyed with the hash of this device's token,
///    over the key it holds. Checked here against the key seen: only the
///    hub this device paired with can make it (or someone who captured the
///    token when it crossed the Wi-Fi in the clear: §5's limit).
/// 3. Only then, pinned to that key, the token goes, for a new one.
pub fn upgrade(host: &str, http_port: u16, token: &str, device_id: &str) -> Result<Option<Upgraded>, TransportError> {
    let Some(tls_port) = hello(&format!("{host}:{http_port}"))?.tls_port else { return Ok(None) };
    let mut nonce = [0u8; 32];
    getrandom::getrandom(&mut nonce).expect("random bytes");
    let (tls, seen) = crate::tls::recording_config();
    let r = agent_with(Some(&tls))
        .post(&format!("{}/v1/pin", https(host, tls_port)?))
        .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
        .fetch_json(json!({ "device_id": device_id, "nonce": crate::pairlink::b64(&nonce) }))
        .map_err(map_err)?;
    let v = json_of(r)?;
    let pin = (*seen.lock().unwrap()).ok_or_else(|| TransportError::Permanent(PIN_UNCONFIRMED.into()))?;
    let proof = v.get("proof").and_then(Value::as_str).and_then(crate::pairlink::nonce_of);
    let key: [u8; 32] = sha2::Sha256::digest(token.as_bytes()).into();
    let ok = proof.is_some_and(|p| {
        let want = crate::tls::pin_proof(&key, &pin, &nonce, device_id);
        // Same time whatever it's given.
        p.iter().zip(want.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    });
    if !ok {
        return Err(TransportError::Permanent(PIN_UNCONFIRMED.into()));
    }
    let token = rotate(host, tls_port, token, &pin)?;
    Ok(Some(Upgraded { pin, tls_port, token }))
}

/// A new token for this device, over TLS pinned to `pin` (hub-tls.md §5):
/// the old one works until the new one's first use, over TLS only.
pub fn rotate(host: &str, tls_port: u16, token: &str, pin: &crate::Pin) -> Result<String, TransportError> {
    let t = HttpTransport::pinned(&format!("{host}:{tls_port}"), token, pin);
    let r = t
        .agent
        .post(&t.url("/v1/token/rotate")?)
        .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
        .set("Authorization", &format!("Bearer {token}"))
        .fetch_json(json!({}))
        .map_err(|e| t.err(e))?;
    let v = json_of(r)?;
    let new = v.get("token").and_then(Value::as_str).unwrap_or("").to_string();
    if new.is_empty() || new.len() > 128 {
        return Err(TransportError::Permanent("bad answer from the Mac".into()));
    }
    Ok(new)
}

/// A token's SHA-256 in hex, as the hub keeps it: so a device can know
/// which of its tokens it's given, without keeping any.
pub fn token_hash(token: &str) -> String {
    sha2::Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// `https://host:port`, the host checked as any address is (`base`).
fn https(host: &str, port: u16) -> Result<String, TransportError> {
    let b = base(&format!("{host}:{port}"))?;
    Ok(match b.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => b,
    })
}

#[derive(Clone, PartialEq)]
pub struct Paired {
    pub token: String,
    pub hub_id: String,
    pub library_id: String,
}

/// Never the token (a panic or a log line carrying one stays safe).
impl std::fmt::Debug for Paired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paired").field("hub_id", &self.hub_id).field("library_id", &self.library_id).finish_non_exhaustive()
    }
}

/// Pair with the code the Mac shows.
pub fn pair(addr: &str, code: &str, device_id: &str, device_name: &str) -> Result<Paired, TransportError> {
    let r = agent()
        .post(&format!("{}/v1/pair", base(addr)?))
        .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
        .fetch_json(json!({ "code": code, "device_id": device_id, "device_name": device_name }))
        .map_err(map_err)?;
    let v = json_of(r)?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Paired { token: s("token"), hub_id: s("hub_id"), library_id: s("library_id") })
}

/// Pair with a pairing link (the QR code, hub-tls.md §2): over TLS to the
/// link's address, pinned to its key before anything is sent, then the
/// one-time secret for a token. Another key: `tls::IDENTITY_CHANGED`,
/// and the secret never leaves the device.
pub fn pair_with_link(link: &crate::PairLink, device_id: &str, device_name: &str) -> Result<Paired, TransportError> {
    let (tls, refused) = crate::tls::pinned_config(link.pin);
    let url = format!("https://{}:{}/v1/pair/link", link.host, link.port);
    let secret = crate::pairlink::secret_text(&link.secret);
    let r = agent_with(Some(&tls))
        .post(&url)
        .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
        .fetch_json(json!({ "secret": secret, "device_id": device_id, "device_name": device_name }));
    let r = r.map_err(|e| if refused.load(std::sync::atomic::Ordering::SeqCst) { TransportError::Permanent(crate::tls::IDENTITY_CHANGED.into()) } else { map_err(e) })?;
    let v = json_of(r)?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let p = Paired { token: s("token"), hub_id: s("hub_id"), library_id: s("library_id") };
    // The answer, checked like any other input: the Mac in the link, a token.
    if p.hub_id != link.hub_id {
        return Err(TransportError::Permanent("this answer isn't from the Mac in the pairing code".into()));
    }
    if p.token.is_empty() || p.token.len() > 128 || p.library_id.is_empty() || p.library_id.len() > 128 {
        return Err(TransportError::Permanent("bad answer from the Mac".into()));
    }
    Ok(p)
}

/// `name` as one URL path segment: everything but unreserved characters
/// escaped, as UTF-8.
pub(crate) fn segment(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// For pictures: up to 20 MiB, so more time to send and read.
fn file_agent(tls: Option<&Arc<rustls::ClientConfig>>) -> ureq::Agent {
    builder(tls)
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(60))
        .timeout_write(Duration::from_secs(60))
        .build()
}

pub struct HttpTransport {
    /// The base URL, or why the address was refused: then every call
    /// fails with that, without connecting, and nothing is marked pushed.
    base: Result<String, TransportError>,
    token: String,
    agent: ureq::Agent,
    files: ureq::Agent,
    /// Pinned (`pinned`): set when the server showed another key.
    refused: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl HttpTransport {
    /// A hub or server at `addr` (see `base`), trusting Mozilla's roots.
    pub fn new(addr: &str, token: &str) -> HttpTransport {
        HttpTransport { base: base(addr), token: token.into(), agent: agent(), files: file_agent(None), refused: None }
    }

    /// The Mac's hub over TLS, trusting only its key `pin` (whatever the
    /// certificate's names and dates). A bare `host:port` means https; a
    /// plain `http://` address is refused before connecting, so a pinned
    /// device never falls back to sending its token in the clear. Another
    /// key fails every call with `tls::IDENTITY_CHANGED`, nothing sent.
    pub fn pinned(addr: &str, token: &str, pin: &crate::Pin) -> HttpTransport {
        let base = base(addr).and_then(|b| match b.strip_prefix("http://") {
            Some(_) if addr.trim().starts_with("http://") => Err(refuse(addr, "this hub is pinned: only https")),
            Some(rest) => Ok(format!("https://{rest}")),
            None => Ok(b),
        });
        let (tls, refused) = crate::tls::pinned_config(*pin);
        HttpTransport { base, token: token.into(), agent: agent_with(Some(&tls)), files: file_agent(Some(&tls)), refused: Some(refused) }
    }

    fn err(&self, e: ureq::Error) -> TransportError {
        match &self.refused {
            Some(r) if r.load(std::sync::atomic::Ordering::SeqCst) => TransportError::Permanent(crate::tls::IDENTITY_CHANGED.into()),
            _ => map_err(e),
        }
    }

    /// The same, trusting only the certificate `der` (DER) for https.
    pub fn with_trusted_certificate(addr: &str, token: &str, der: &[u8]) -> HttpTransport {
        match trusting(der) {
            Ok(tls) => HttpTransport { base: base(addr), token: token.into(), agent: agent_with(Some(&tls)), files: file_agent(Some(&tls)), refused: None },
            Err(e) => HttpTransport { base: Err(e), token: token.into(), agent: agent(), files: file_agent(None), refused: None },
        }
    }

    fn url(&self, path: &str) -> Result<String, TransportError> {
        self.base.clone().map(|b| format!("{b}{path}"))
    }
}

impl Transport for HttpTransport {
    /// Its `hello` says `"chats": 1` (an older hub says nothing).
    fn reads_chats(&self) -> Result<bool, TransportError> {
        let r = self.agent.get(&self.url("/v1/hello")?).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(|e| self.err(e))?;
        Ok(json_of(r)?.get("chats").and_then(Value::as_u64) == Some(1))
    }

    /// Its `hello` says `"ai_access": 1` (an older hub says nothing).
    fn reads_ai_access(&self) -> Result<bool, TransportError> {
        let r = self.agent.get(&self.url("/v1/hello")?).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(|e| self.err(e))?;
        Ok(json_of(r)?.get("ai_access").and_then(Value::as_u64) == Some(1))
    }

    /// Its `hello` says `"recordings": 1` (an older hub says nothing).
    fn takes_recordings(&self) -> Result<bool, TransportError> {
        let r = self.agent.get(&self.url("/v1/hello")?).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(|e| self.err(e))?;
        Ok(json_of(r)?.get("recordings").and_then(Value::as_u64) == Some(1))
    }

    /// Its `hello` says `"files": 1` (an older hub says nothing).
    fn takes_files(&self) -> Result<bool, TransportError> {
        let r = self.agent.get(&self.url("/v1/hello")?).set(PROTOCOL_HEADER, &PROTOCOL.to_string()).fetch().map_err(|e| self.err(e))?;
        Ok(json_of(r)?.get("files").and_then(Value::as_u64) == Some(1))
    }

    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        let url = self.url("/v1/changes")?;
        let payloads: Vec<String> = changes.iter().map(Change::to_json).collect();
        let r = self
            .agent
            .post(&url)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .fetch_json(json!({ "changes": payloads }))
            .map_err(|e| self.err(e))?;
        let v = json_of(r)?;
        let stale = v
            .get("stale")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        // The last row it stored, if it says (a hub that doesn't: none).
        let acked = v.get("acked").and_then(|a| Some((a.get("seq")?.as_u64()?, a.get("id")?.as_str()?.to_string())));
        Ok(PushResult { stale, acked: acked.filter(|(_, id)| learning_skills_sync::valid_change_id(id)) })
    }

    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.pull_from(&learning_skills_sync::Cursor { after, ..Default::default() }, limit)
    }
    fn pull_from(&self, from: &learning_skills_sync::Cursor, limit: usize) -> Result<PullResult, TransportError> {
        let after = from.after;
        let mut req = self
            .agent
            .get(&self.url("/v1/changes")?)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .query("limit", &limit.to_string());
        if let Some(a) = after {
            req = req.query("after", &a.to_string());
        }
        // Only with a cursor, and only a well-formed id (one from an older
        // cursor's meta may be anything).
        if let Some(id) = from.after_id.as_deref().filter(|id| after.is_some() && learning_skills_sync::valid_change_id(id)) {
            req = req.query("after_id", id);
        }
        // The log's fingerprint there (restore-cursor-check.md): an older
        // hub ignores the key.
        if let Some(fp) = from.after_fp.as_deref().filter(|fp| after.is_some() && learning_skills_sync::valid_fp(fp)) {
            req = req.query("after_fp", fp);
        }
        if let Some((seq, id)) = from.acked.as_ref().filter(|(_, id)| learning_skills_sync::valid_change_id(id)) {
            req = req.query("acked", &seq.to_string()).query("acked_id", id);
        }
        let v = json_of(req.fetch().map_err(|e| self.err(e))?)?;
        if let Some(why) = v.get("start_over") {
            let reason = why.get("reason").and_then(Value::as_str).unwrap_or("");
            return Ok(PullResult { next_cursor: after.unwrap_or(0), start_over: Some(learning_skills_sync::StartOver::from_wire(reason)), ..PullResult::default() });
        }
        let list = v.get("changes").and_then(Value::as_array).into_iter().flatten();
        let mut fps = std::collections::BTreeMap::new();
        let rows: Vec<(u64, String)> = list
            .map(|c| {
                let seq = c.get("seq").and_then(Value::as_u64).unwrap_or(0);
                // Kept only well-formed (`valid_fp`); an older hub sends none.
                if let Some(fp) = c.get("fp").and_then(Value::as_str).filter(|fp| learning_skills_sync::valid_fp(fp)) {
                    fps.insert(seq, fp.to_string());
                }
                (seq, c.get("payload").and_then(Value::as_str).unwrap_or_default().to_string())
            })
            .collect();
        // Up to a change this build can't read (a newer version), which
        // stops the pull there: the cursor never passes it.
        let has_more = v.get("has_more").and_then(Value::as_bool).unwrap_or(false);
        let mut r = PullResult::from_rows(rows, after.unwrap_or(0), has_more);
        r.fps = fps;
        Ok(r)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        self.files
            .put(&self.url(&format!("/v1/assets/{}", segment(name)))?)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("X-Sha256", sha256)
            .set("Content-Type", assets::mime(ext))
            .fetch_bytes(bytes)
            .map_err(|e| self.err(e))?;
        Ok(())
    }

    /// From the file, its length said: never held, never chunked.
    fn put_file(&self, name: &str, path: &std::path::Path, sha256: &str) -> Result<(), TransportError> {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        let mut file = std::fs::File::open(path).map_err(|e| TransportError::Permanent(e.to_string()))?;
        let len = file.metadata().map_err(|e| TransportError::Permanent(e.to_string()))?.len();
        self.files
            .put(&self.url(&format!("/v1/assets/{}", segment(name)))?)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("X-Sha256", sha256)
            .set("Content-Type", assets::mime(ext))
            .set("Content-Length", &len.to_string())
            .fetch_reader(&mut (&mut file).take(len))
            .map_err(|e| self.err(e))?;
        Ok(())
    }

    /// Into `out` as it comes; more than `max` is refused, nothing of it
    /// kept by the caller. A read that fails is "offline" (cut off); a
    /// write that fails, the caller's own error.
    fn get_into(&self, name: &str, out: &mut dyn std::io::Write, max: u64) -> Result<Option<String>, TransportError> {
        let r = match self
            .files
            .get(&self.url(&format!("/v1/assets/{}", segment(name)))?)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token))
            .fetch()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(e) => return Err(self.err(e)),
        };
        let sha256 = r.header("X-Sha256").unwrap_or("").to_string();
        let mut from = r.into_reader().take(max + 1);
        let mut buf = vec![0u8; 64 << 10];
        let mut got = 0u64;
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(TransportError::Offline),
            };
            got += n as u64;
            if got > max {
                return Err(TransportError::TooBig(format!("at most {max} bytes")));
            }
            out.write_all(&buf[..n]).map_err(|e| TransportError::Permanent(e.to_string()))?;
        }
        Ok(Some(sha256))
    }

    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        let mut req = self
            .files
            .get(&self.url(&format!("/v1/assets/{}", segment(name)))?)
            .set(PROTOCOL_HEADER, &PROTOCOL.to_string())
            .set("Authorization", &format!("Bearer {}", self.token));
        if let Some(w) = png_width {
            req = req.query("as", "png").query("w", &w.to_string());
        }
        let r = match req.fetch() {
            Ok(r) => r,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(e) => return Err(self.err(e)),
        };
        let sha256 = r.header("X-Sha256").unwrap_or("").to_string();
        let mut bytes = Vec::new();
        // At most the largest file of its kind (and a bit): a cut-off or
        // endless answer fails the hash check rather than filling the phone.
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        r.into_reader().take(assets::max_bytes(ext).max(assets::MAX_BYTES) + 1).read_to_end(&mut bytes).map_err(|_| TransportError::Offline)?;
        Ok(Some(Fetched { bytes, sha256 }))
    }
}

/// The phone's side of the AI relay: calls on `HttpTransport`.
#[path = "relay_client.rs"]
pub mod relay_client;

#[cfg(test)]
mod tests {
    use super::*;

    /// A pairing holds the device's token: its debug form never prints it.
    #[test]
    fn a_pairing_never_prints_its_token() {
        let token = "SECRET-token-abc123".to_string();
        let p = Paired { token: token.clone(), hub_id: "hub".into(), library_id: "lib".into() };
        for shown in [format!("{p:?}"), format!("{p:#?}")] {
            assert!(!shown.contains(&token), "{shown}");
            assert!(shown.contains("hub") && shown.contains("lib"), "{shown}");
        }
    }

    fn refused(addr: &str) -> bool {
        matches!(base(addr), Err(TransportError::Permanent(_)))
    }

    #[test]
    fn a_bare_address_on_the_lan_or_this_machine_stays_plain_http() {
        // What the engine builds from Bonjour today: host:port.
        for (addr, want) in [
            ("127.0.0.1:8080", "http://127.0.0.1:8080"),
            ("localhost:8080", "http://localhost:8080"),
            ("192.168.1.20:52000", "http://192.168.1.20:52000"),
            ("10.0.0.7:1", "http://10.0.0.7:1"),
            ("172.16.0.1:1", "http://172.16.0.1:1"),
            ("172.31.255.255:1", "http://172.31.255.255:1"),
            ("169.254.3.4:1", "http://169.254.3.4:1"),
            ("[::1]:8080", "http://[::1]:8080"),
            ("[fe80::1]:8080", "http://[fe80::1]:8080"),
            ("[fd12:3456::1]:8080", "http://[fd12:3456::1]:8080"),
            ("Studio-Mac.local:52000", "http://Studio-Mac.local:52000"),
        ] {
            assert_eq!(base(addr).unwrap(), want, "{addr}");
        }
    }

    #[test]
    fn a_bare_address_anywhere_else_gets_https() {
        for (addr, want) in [
            ("sync.example.org", "https://sync.example.org"),
            ("sync.example.org:8443", "https://sync.example.org:8443"),
            ("203.0.113.7:443", "https://203.0.113.7:443"),
            ("172.32.0.1:1", "https://172.32.0.1:1"),
            ("[2001:db8::1]:443", "https://[2001:db8::1]:443"),
        ] {
            assert_eq!(base(addr).unwrap(), want, "{addr}");
        }
    }

    #[test]
    fn https_is_kept_as_given() {
        assert_eq!(base("https://sync.example.org/").unwrap(), "https://sync.example.org");
        assert_eq!(base("https://127.0.0.1:8443").unwrap(), "https://127.0.0.1:8443");
    }

    #[test]
    fn plain_http_is_allowed_only_on_the_lan_and_this_machine() {
        assert_eq!(base("http://127.0.0.1:9/").unwrap(), "http://127.0.0.1:9");
        assert_eq!(base("http://192.168.0.2:9").unwrap(), "http://192.168.0.2:9");
        assert_eq!(base("http://[::ffff:192.168.0.2]:9").unwrap(), "http://[::ffff:192.168.0.2]:9");
        for addr in [
            "http://sync.example.org",
            "http://203.0.113.7:80",
            "http://[2001:db8::1]:80",
            // Look-alikes: the host is what counts, not the text.
            "http://192.168.1.5.evil.example:80",
            "http://localhost.evil.example",
            "http://127.0.0.1@evil.example",
            "http://evil.example#@127.0.0.1",
            "http://[::ffff:203.0.113.7]:80",
            "HTTP://sync.example.org",
        ] {
            assert!(refused(addr), "{addr} should be refused");
        }
    }

    #[test]
    fn other_schemes_and_nonsense_are_refused() {
        for addr in ["ftp://192.168.0.2", "file:///etc/passwd", "", "http://", "https://", "javascript:alert(1)", "192.168.0.2:notaport"] {
            assert!(refused(addr), "{addr:?} should be refused");
        }
    }

    #[test]
    fn protocol_2s_refusals_are_told_apart() {
        let e = |code: u16, body: Value| status_error(code, &body, None);
        assert_eq!(e(401, json!({ "error": "signed_out", "message": "signed out" })), TransportError::SignedOut);
        assert_eq!(e(401, json!({ "error": "unauthorized", "message": "pair again" })), TransportError::Unauthorized);
        assert_eq!(e(401, Value::Null), TransportError::Unauthorized, "today's Mac hub");
        assert_eq!(e(402, json!({ "error": "over_plan", "message": "this account is full" })), TransportError::OverPlan("this account is full".into()));
        assert_eq!(e(402, Value::Null), TransportError::OverPlan("HTTP 402".into()));
        assert_eq!(e(409, json!({ "error": "moved", "to": "https://sync.example.org" })), TransportError::Moved("https://sync.example.org".into()));
        assert!(matches!(e(409, json!({ "error": "moved" })), TransportError::Permanent(_)), "moved, but not where to");
        assert_eq!(e(409, json!({ "error": "conflict", "message": "another picture has this name" })), TransportError::Permanent("another picture has this name".into()));
        // The refusal library-id-check.md proposes, as a client from
        // before it sees it: a lasting refusal, never "moved" and never
        // "pair again".
        assert!(matches!(e(409, json!({ "error": "wrong_library", "library_id": "lib-b" })), TransportError::Permanent(_)), "wrong_library today");
        // Sign-up closed: a refusal to explain, not "not paired".
        assert_eq!(e(403, json!({ "error": "closed_beta", "message": "sign-up isn't open yet" })), TransportError::Permanent("sign-up isn't open yet".into()));
        assert_eq!(e(403, Value::Null), TransportError::Unauthorized);
        // Unchanged.
        assert_eq!(e(426, Value::Null), TransportError::UpgradeRequired);
        assert_eq!(e(413, json!({ "message": "at most 2 MiB" })), TransportError::TooBig("at most 2 MiB".into()));
        // A picture's refusals are told apart by their `error`, never by
        // the hub's words.
        use learning_skills_sync::files::{REFUSED_CHANGED, REFUSED_NOT_A_PICTURE};
        assert_eq!(e(400, json!({ "error": "not_a_picture", "message": "png: bad header" })), TransportError::Permanent(REFUSED_NOT_A_PICTURE.into()));
        assert_eq!(e(400, json!({ "error": "bad_hash", "message": "cut off?" })), TransportError::Permanent(REFUSED_CHANGED.into()));
        assert_eq!(e(400, json!({ "error": "bad_request", "message": "X-Sha256 is missing" })), TransportError::Permanent("X-Sha256 is missing".into()));
        assert_eq!(status_error(429, &Value::Null, Some(Duration::from_secs(3))), TransportError::RetryLater(Some(Duration::from_secs(3))));
        assert_eq!(e(503, Value::Null), TransportError::RetryLater(None));
        // The Mac's full disk, in today's words: its own error, paced as
        // "retry later" is. Any other storage 500 stays "retry later".
        let full = json!({ "error": "storage", "message": learning_skills_sync::HUB_DISK_FULL });
        assert_eq!(status_error(500, &full, Some(Duration::from_secs(5))), TransportError::HubDiskFull(Some(Duration::from_secs(5))));
        assert_eq!(e(500, json!({ "error": "storage", "message": "server error" })), TransportError::RetryLater(None));
        assert_eq!(e(503, json!({ "error": "busy", "message": learning_skills_sync::HUB_DISK_FULL })), TransportError::RetryLater(None));
        // The hub's 507 (owner, 2026-12-22): its code, its pacing.
        let five_min = Some(Duration::from_secs(300));
        assert_eq!(status_error(507, &json!({ "error": "disk_full", "message": learning_skills_sync::HUB_DISK_FULL }), five_min), TransportError::HubDiskFull(five_min));
        assert_eq!(e(507, Value::Null), TransportError::HubDiskFull(None));
        // An older client (today's mapping, before HubDiskFull) reads 507 as
        // "retry later": busy, as it says today, and nothing lost.
        let older = |code: u16| matches!(code, 429 | 500..=599);
        assert!(older(507));
        assert_eq!(e(400, json!({ "error": "bad_email", "message": "that isn't an email address" })), TransportError::Permanent("that isn't an email address".into()));
    }

    #[test]
    fn a_refused_address_fails_every_call_without_connecting() {
        let t = HttpTransport::new("http://203.0.113.7:80", "token");
        let start = std::time::Instant::now();
        assert!(matches!(t.pull(None, 10), Err(TransportError::Permanent(_))));
        assert!(matches!(t.push(&[]), Err(TransportError::Permanent(_))));
        assert!(matches!(t.put_asset("a.png", b"x", "00"), Err(TransportError::Permanent(_))));
        assert!(matches!(t.get_asset("a.png", None), Err(TransportError::Permanent(_))));
        assert!(matches!(hello("http://203.0.113.7:80"), Err(TransportError::Permanent(_))));
        assert!(matches!(pair("http://203.0.113.7:80", "123456", "d", "D"), Err(TransportError::Permanent(_))));
        // TEST-NET-3 never answers: a connect attempt would take seconds.
        assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
    }

    /// The hub took the change, and `ureq` panicked on its answer. The
    /// round fails as when offline, the change isn't marked pushed, and
    /// sending it again changes nothing.
    #[cfg(feature = "server")]
    #[test]
    fn a_push_whose_answer_panics_is_sent_again() {
        use crate::{HubServer, Options, pair};
        use learning_skills_core::Library;
        use learning_skills_store::{log, open_at, open_in_memory, read_library, save_changes_in};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let dir = std::env::temp_dir().join(format!("lsa-net-panic-{}-{}", std::process::id(), learning_skills_store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let mac = open_at(&dir.join("library.db")).unwrap();
        log::enable_sync(&mac, None).unwrap();
        let pushes = Arc::new(AtomicUsize::new(0));
        let mut o = Options::new(dir.join("library.db"), "Mac", "hub-1", &log::library_id(&mac));
        o.bind = std::net::Ipv4Addr::LOCALHOST.into();
        o.advertise = false;
        let n = pushes.clone();
        o.on_push = Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        });
        let hub = HubServer::start(o).unwrap();
        let addr = format!("127.0.0.1:{}", hub.port);
        let paired = pair(&addr, &hub.new_code(), "p1", "Phone").unwrap();
        let phone = open_in_memory().unwrap();
        log::enable_sync(&phone, Some(&paired.library_id)).unwrap();
        let mut lib = Library::new();
        lib.add_for_tests("From the phone", None);
        save_changes_in(&phone, &mut lib, 1).unwrap();

        let cut = Arc::new(AtomicBool::new(true));
        let c = cut.clone();
        let mut t = HttpTransport::new(&addr, &paired.token);
        t.agent = builder(None)
            .middleware(move |r: ureq::Request, next: ureq::MiddlewareNext| -> Result<ureq::Response, ureq::Error> {
                let push = r.method() == "POST";
                let r = next.handle(r)?;
                assert!(!(push && c.load(Ordering::SeqCst)), "failed to read exact buffer length from stream");
                Ok(r)
            })
            .build();
        let waiting = || log::pending(&phone).unwrap().iter().map(|p| p.0.to_json()).collect::<Vec<_>>();
        let before = waiting();
        assert!(!before.is_empty());
        let e = learning_skills_sync::sync_once(&phone, &t).unwrap_err();
        assert_eq!(e.to_string(), TransportError::Offline.to_string());
        assert_eq!(pushes.load(Ordering::SeqCst), 1, "the hub has it");
        assert_eq!(waiting(), before, "and the phone still means to send it");

        cut.store(false, Ordering::SeqCst);
        learning_skills_sync::sync_once(&phone, &t).unwrap();
        assert!(waiting().is_empty());
        learning_skills_sync::sync_once(&mac, &learning_skills_hub::LocalTransport { hub: hub.hub() }).unwrap();
        assert_eq!(read_library(&mac).unwrap().roots().len(), 1, "one note, once");
        hub.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
