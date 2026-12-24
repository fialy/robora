//! The hub's HTTP server: one thread, blocking (`tiny_http`), so the GPUI
//! app needs no async runtime for it. Plain HTTP on the local network,
//! and, given a key (`Options::tls`), HTTPS beside it: the TLS front
//! (`tls.rs`) forwards to a second server on this machine's loopback only,
//! so the handler knows a request came over TLS. Pairing by link
//! (`/v1/pair/link`) is answered only there.

use learning_skills_pictures::helper::{HelperError, SvgPictures};
use crate::pairing::{self, Code, LinkCode, PairedDevice};
use crate::{MAX_BODY_BYTES, MAX_PUSH_CHANGES, PROTOCOL, PROTOCOL_HEADER, SERVICE_TYPE};
use learning_skills_hub::{Hub, SharedHub, SqliteStorage};
use learning_skills_store::assets;
use learning_skills_store::files;
use learning_skills_store::change::Change;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

/// Requests one device may make per second before it's told to wait.
const RATE_PER_SEC: u32 = 30;

/// Requests without a valid token, per device address and minute, before
/// it's told to wait (429 `slow_down`, Retry-After). Each limit is at
/// least 5 times what our own apps send at their fastest:
/// - hello: the iPhone asks once per Mac it finds on the network, when it
///   starts looking (foreground, Wi-Fi back), 1 to 4 times, at most about
///   10 a minute if the app is flipped often; Neovim only in :LskillsPair.
///   Its sync rounds send none.
/// - pairing by code or link: typed or scanned by hand, at most 5 tries a
///   code, about 6 a minute.
/// - pin for a device the hub doesn't know: the upgrade to TLS, once per
///   device, plus retries (the iPhone backs off 2^n s): at most 2 a minute.
/// - a wrong token: the iPhone stops at the first; Neovim with a revoked
///   one tries every 3 s while editing, about 20 a minute.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Open {
    Hello,
    Pair,
    Pin,
    BadToken,
}

impl Open {
    fn per_minute(self) -> u32 {
        match self {
            Open::Hello => 60,
            Open::Pair => 30,
            Open::Pin => 20,
            Open::BadToken => 100,
        }
    }
}

/// Addresses the open limits hold at most; past it, a new one is counted
/// with the unknown ones.
const PEERS_MAX: usize = 4096;
const MINUTE: Duration = Duration::from_secs(60);

/// Requests without a valid token in this minute, per kind and device
/// address (an IPv6 one by its /64; `None`: an address the hub doesn't
/// know, all in one budget).
#[derive(Default)]
struct OpenLimits {
    seen: HashMap<(Open, Option<IpAddr>), (Instant, u32)>,
}

impl OpenLimits {
    /// One more request of `kind` from `peer` at `now`: the seconds to
    /// wait if it's over its limit.
    fn over(&mut self, kind: Open, peer: Option<IpAddr>, now: Instant) -> Option<u64> {
        let fresh = |t: &Instant| now.saturating_duration_since(*t) < MINUTE;
        let mut key = (kind, peer.map(budget_of));
        if !self.seen.contains_key(&key) && self.seen.len() >= PEERS_MAX {
            self.seen.retain(|_, (t, _)| fresh(t));
            if self.seen.len() >= PEERS_MAX {
                key = (kind, None);
            }
        }
        let e = self.seen.entry(key).or_insert((now, 0));
        if !fresh(&e.0) {
            *e = (now, 0);
        }
        e.1 = e.1.saturating_add(1);
        let left = MINUTE.saturating_sub(now.saturating_duration_since(e.0));
        (e.1 > kind.per_minute()).then(|| left.as_secs().max(1))
    }
}

/// Whose budget an address counts in: an IPv4 one its own; an IPv6 one
/// its /64, as one host can send from any address in it.
///
/// No device reaches the hub over IPv6 today: it listens on IPv4 only
/// (`Options::new`'s `bind`, pinned by a test). If it ever listens on
/// IPv6, this must become per address, with at most 16 addresses per /64
/// (the rest sharing the /64's budget): every device on link-local
/// `fe80::/64` would otherwise share one budget, an attacker's included.
fn budget_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
        v4 => v4,
    }
}

/// The device's address, from the front's `x-lsk-peer` line
/// (`framer::PEER_HEADER`): only on a connection from loopback (the
/// front's; the hub's servers listen nowhere else), and only one good
/// one. Anything else: unknown.
fn peer_from(remote: Option<SocketAddr>, values: &[&str]) -> Option<IpAddr> {
    if !remote.is_some_and(|r| r.ip().is_loopback()) {
        return None;
    }
    match values {
        [one] => one.trim().parse().ok(),
        _ => None,
    }
}

fn peer_of(req: &Request) -> Option<IpAddr> {
    let values: Vec<&str> = req.headers().iter().filter(|h| h.field.equiv(crate::framer::PEER_HEADER)).map(|h| h.value.as_str()).collect();
    peer_from(req.remote_addr().copied(), &values)
}

/// The seconds `req`'s device must wait before another request of `kind`.
fn open_limited(s: &Shared, req: &Request, kind: Open) -> Option<u64> {
    relock(&s.open).over(kind, peer_of(req), Instant::now())
}

fn slow_down(req: Request, wait: u64) {
    reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())])
}

/// A request whose token isn't good: 401, or 429 once its address has
/// sent too many.
fn unauthorized(s: &Shared, req: Request) {
    match open_limited(s, &req, Open::BadToken) {
        Some(wait) => slow_down(req, wait),
        None => error(req, 401, "unauthorized", "pair again"),
    }
}
const PULL_MAX: usize = 500;

pub struct Options {
    /// The database holding the hub's log and the paired devices (the
    /// Mac's `library.db`).
    pub db_path: PathBuf,
    /// Shown to phones (the Mac's name).
    pub name: String,
    pub hub_id: String,
    pub library_id: String,
    /// Where to listen: all interfaces on the LAN, `127.0.0.1` in tests.
    pub bind: IpAddr,
    /// Try this port first (the one used last time); 0: any.
    pub port: u16,
    /// Advertise with Bonjour.
    pub advertise: bool,
    /// Called (on the server thread) after a push stored something.
    pub on_push: Box<dyn Fn() + Send + Sync>,
    /// HTTPS beside HTTP, with the Mac's key; `None`: HTTP only.
    pub tls: Option<crate::TlsOptions>,
    /// The AI relay (`relay`): the Mac's side, if it has one.
    pub ai: Option<Arc<dyn crate::relay::AiRelay>>,
    /// A long poll's wait (`relay::POLL_WAIT`; tests: shorter).
    pub poll_wait: Duration,
    /// Where SVGs are measured and drawn (2c): the helper process this
    /// program starts; tests: a fake.
    pub svg: Arc<dyn SvgPictures>,
    /// Requests handled at once, per server (HTTP, and HTTPS's inner
    /// one): a device that sends or reads slowly holds one of them, not
    /// the hub. More waiting than `QUEUE` get 503 `busy`.
    pub workers: usize,
    /// After the hub answered without reading all of a request (a refused
    /// upload), how long the front still reads and throws away what the
    /// device sends, so it hears the answer; then the connection closes.
    pub refused_read: Duration,
    /// How long each request's body may take, through the front.
    pub bodies: crate::BodyLimits,
    /// How long a request's head may take, through the front: from its
    /// first byte, or from the connection (or its handshake).
    pub head_timeout: Duration,
}

impl Options {
    pub fn new(db_path: PathBuf, name: &str, hub_id: &str, library_id: &str) -> Options {
        Options {
            db_path,
            name: name.into(),
            hub_id: hub_id.into(),
            library_id: library_id.into(),
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            advertise: true,
            on_push: Box::new(|| {}),
            tls: None,
            ai: None,
            poll_wait: crate::relay::POLL_WAIT,
            svg: learning_skills_pictures::helper::this_program(),
            workers: 4,
            refused_read: Duration::from_secs(30),
            bodies: crate::BodyLimits::default(),
            head_timeout: Duration::from_secs(10),
        }
    }
}

/// SVG uploads and drawings at once, each on a thread of its own (the
/// helper may take up to 10 s): past it, "try again in a moment".
const MAX_SVG_JOBS: usize = 4;

struct Shared {
    hub: SharedHub,
    db: Mutex<Connection>,
    /// The pictures: `assets/` next to the database.
    assets: PathBuf,
    /// The recordings: `audio/` next to it (owner, 2026-12-22).
    audio: PathBuf,
    name: String,
    hub_id: String,
    library_id: String,
    code: Mutex<Option<Code>>,
    /// The pairing link on screen now (its secret's hash).
    link: Mutex<Option<LinkCode>>,
    /// With TLS: its port and the Mac's key, set once the front is up.
    tls: std::sync::OnceLock<(u16, crate::Pin)>,
    rate: Mutex<HashMap<String, (Instant, u32)>>,
    /// Devices whose push or upload the full disk refused, and when; for
    /// the Mac's card. A device's next stored push or upload clears it.
    disk_full: Mutex<HashMap<String, Instant>>,
    /// Requests without a valid token, per device address.
    open: Mutex<OpenLimits>,
    on_push: Box<dyn Fn() + Send + Sync>,
    relay: crate::relay::Relay,
    svg: Arc<dyn SvgPictures>,
    svg_jobs: std::sync::atomic::AtomicUsize,
}

pub struct HubServer {
    pub port: u16,
    /// The address it listens on (`Options::bind`; unspecified: every
    /// interface).
    pub bound: std::net::IpAddr,
    /// The host name it advertises over Bonjour (`lskills-<id>.local`),
    /// while it does.
    pub host: Option<String>,
    /// The HTTPS port, when started with `Options::tls`.
    pub tls_port: Option<u16>,
    /// The pin of the Mac's key, when started with `Options::tls`.
    pub pin: Option<crate::Pin>,
    front: Option<crate::tls::Front>,
    /// Plain HTTP's front; `server` behind it, on loopback only.
    http_front: Option<crate::tls::Front>,
    shared: Arc<Shared>,
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
    /// Behind the TLS front: on loopback only.
    inner: Option<(Arc<Server>, JoinHandle<()>)>,
    mdns: Option<(mdns_sd::ServiceDaemon, String)>,
}

impl HubServer {
    pub fn start(o: Options) -> std::io::Result<HubServer> {
        Self::start_with(o, None)
    }

    /// `start`, the hub's log in `storage` if given (tests: one that
    /// panics on purpose); else in the database, as always.
    fn start_with(o: Options, storage: Option<Box<dyn learning_skills_hub::Storage>>) -> std::io::Result<HubServer> {
        let io = |e: rusqlite::Error| std::io::Error::other(e.to_string());
        // The key first: one that can't be had stops the start before any
        // port is bound, so a caller that starts again without TLS gets
        // the same HTTP port.
        let key = o.tls.as_ref().map(crate::HubKey::of).transpose()?;
        let db = Connection::open(&o.db_path).map_err(io)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(io)?;
        pairing::schema(&db).map_err(io)?;
        assets::schema(&db).map_err(io)?;
        let assets_dir = o.db_path.parent().unwrap_or(Path::new(".")).join("assets");
        std::fs::create_dir_all(&assets_dir)?;
        let audio_dir = o.db_path.parent().unwrap_or(Path::new(".")).join("audio");
        std::fs::create_dir_all(&audio_dir)?;
        let files_dir = assets_dir.join(files::DIR);
        for dir in [&assets_dir, &audio_dir, &files_dir] {
            // Never through a link.
            if std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
                remove_cut_off_uploads(dir);
            }
        }
        let storage = match storage {
            Some(s) => s,
            None => Box::new(SqliteStorage::open(&o.db_path).map_err(io)?),
        };
        let hub = Arc::new(Mutex::new(Hub::new(storage, "local", &o.library_id)));
        // Plain HTTP too goes through a front (`tls::Front::plain`), to a
        // server on loopback only, on a port of its own: the front caps
        // the connections, as it does for HTTPS.
        let server = Arc::new(Server::http(SocketAddr::new(crate::tls::loopback(o.bind), 0)).map_err(|e| std::io::Error::other(e.to_string()))?);
        let server_addr = server.server_addr().to_ip().ok_or_else(|| std::io::Error::other("no loopback address"))?;
        let shared = Arc::new(Shared {
            hub,
            db: Mutex::new(db),
            assets: assets_dir,
            audio: audio_dir,
            name: o.name.clone(),
            hub_id: o.hub_id.clone(),
            library_id: o.library_id,
            code: Mutex::new(None),
            link: Mutex::new(None),
            tls: std::sync::OnceLock::new(),
            rate: Mutex::new(HashMap::new()),
            disk_full: Mutex::new(HashMap::new()),
            open: Mutex::new(OpenLimits::default()),
            on_push: o.on_push,
            relay: crate::relay::Relay { ai: o.ai, waiters: Default::default(), poll_wait: o.poll_wait },
            svg: o.svg,
            svg_jobs: Default::default(),
        });
        let thread = serve_with_workers("hub-http", server.clone(), shared.clone(), Via::Http, o.workers)?;
        let rules = crate::tls::Rules { idle: FRONT_IDLE, head: o.head_timeout, refused_read: o.refused_read, bodies: o.bodies };
        let http_front = crate::tls::Front::plain(o.bind, o.port, FRONT_CONNECTIONS, rules, server_addr)?;
        let port = http_front.port;
        // TLS in front of a second server on loopback: the same hub, the
        // same handler and checks, and it knows the request came over TLS.
        let (front, pin, inner) = match (&o.tls, key) {
            (Some(t), Some(key)) => {
                let config = key.server_config(&o.hub_id)?;
                let inner = Arc::new(Server::http(SocketAddr::new(crate::tls::loopback(o.bind), 0)).map_err(|e| std::io::Error::other(e.to_string()))?);
                let inner_addr = inner.server_addr().to_ip().ok_or_else(|| std::io::Error::other("no loopback address"))?;
                let inner_thread = serve_with_workers("hub-https", inner.clone(), shared.clone(), Via::Tls, o.workers)?;
                let front = crate::tls::Front::start(o.bind, t, config, inner_addr, rules)?;
                (Some(front), Some(key.pin()), Some((inner, inner_thread)))
            }
            _ => (None, None, None),
        };
        let tls_port = front.as_ref().map(|f| f.port);
        if let (Some(port), Some(pin)) = (tls_port, pin) {
            let _ = shared.tls.set((port, pin));
        }
        let mdns = if o.advertise { advertise(&o.name, &o.hub_id, port, tls_port).ok() } else { None };
        let host = mdns.as_ref().map(|_| advertised_host(&o.hub_id));
        Ok(HubServer { port, bound: o.bind, host, tls_port, pin, front, http_front: Some(http_front), shared, server, thread: Some(thread), inner, mdns })
    }

    /// The hub, for the Mac's own sync (`LocalTransport`).
    pub fn hub(&self) -> SharedHub {
        self.shared.hub.clone()
    }

    /// A new pairing link (hub-tls.md §2) for the Mac to show as a QR
    /// code, with `host` its address on the local network now, and its
    /// seconds left; the old link stops working. `None` without TLS.
    /// The secret is in the link only: the hub keeps its hash.
    pub fn new_pair_link(&self, host: &str) -> Option<(String, u64)> {
        let (pin, port) = (self.pin?, self.tls_port?);
        let (code, secret) = LinkCode::new();
        let left = code.seconds_left();
        let link = crate::PairLink {
            hub_id: self.shared.hub_id.clone(),
            name: self.shared.name.clone(),
            host: host.to_string(),
            port,
            secret,
            pin,
            expires: learning_skills_store::now().max(0) as u64 + crate::pairlink::LINK_TTL_SECS,
        };
        *relock(&self.shared.link) = Some(code);
        Some((link.to_link(), left))
    }

    /// The link's seconds left, while it's still good: the QR code goes
    /// from the screen when this is `None` (used, cancelled, expired or
    /// tried 5 times).
    pub fn pair_link_left(&self) -> Option<u64> {
        relock(&self.shared.link).as_ref().filter(|c| c.valid()).map(LinkCode::seconds_left)
    }

    /// Stop the link on screen working.
    pub fn cancel_pairing(&self) {
        *relock(&self.shared.link) = None;
    }

    #[cfg(test)]
    pub(crate) fn age_link_by(&self, d: Duration) {
        if let Some(c) = relock(&self.shared.link).as_mut() {
            c.age_by(d);
        }
    }

    /// Show a new pairing code (the old one stops working).
    pub fn new_code(&self) -> String {
        let c = Code::new();
        let code = c.code.clone();
        *relock(&self.shared.code) = Some(c);
        code
    }

    /// The code and its seconds left, while it's still good.
    pub fn code(&self) -> Option<(String, u64)> {
        relock(&self.shared.code).as_ref().filter(|c| c.valid()).map(|c| (c.code.clone(), c.seconds_left()))
    }

    pub fn cancel_code(&self) {
        *relock(&self.shared.code) = None;
    }

    pub fn devices(&self) -> Vec<PairedDevice> {
        pairing::list(&db(&self.shared)).unwrap_or_default()
    }

    /// The paired devices whose push or upload this Mac's full disk
    /// refused (in the last `DISK_FULL_SHOWN`, and not stored since), by
    /// name, in order: the card says they couldn't sync either.
    pub fn disk_full_devices(&self) -> Vec<String> {
        self.disk_full_devices_at(Instant::now())
    }

    pub(crate) fn disk_full_devices_at(&self, now: Instant) -> Vec<String> {
        let refused: Vec<String> = relock(&self.shared.disk_full)
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) < DISK_FULL_SHOWN)
            .map(|(d, _)| d.clone())
            .collect();
        if refused.is_empty() {
            return Vec::new();
        }
        let mut names: Vec<String> = self.devices().into_iter().filter(|d| refused.contains(&d.device_id)).map(|d| d.name).collect();
        names.sort();
        names
    }

    /// Unpair `device_id`: its token stops working. An error leaves it
    /// paired, its token still working, and it's returned so the Mac can
    /// say so (unpair-failure-said.md); its AI turn ends only once it's
    /// gone.
    pub fn remove_device(&self, device_id: &str) -> rusqlite::Result<()> {
        pairing::remove(&db(&self.shared), device_id)?;
        // Its AI turn ends, and the Mac may sleep again.
        if let Some(ai) = &self.shared.relay.ai {
            ai.device_removed(device_id);
        }
        Ok(())
    }

    /// Stop serving and advertising.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some((d, name)) = self.mdns.take() {
            if let Ok(rx) = d.unregister(&name) {
                let _ = rx.recv_timeout(Duration::from_secs(1));
            }
            let _ = d.shutdown();
        }
        if let Some(mut f) = self.front.take() {
            f.stop();
        }
        if let Some(mut f) = self.http_front.take() {
            f.stop();
        }
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if let Some((s, t)) = self.inner.take() {
            s.unblock();
            let _ = t.join();
        }
    }
}

impl Drop for HubServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The host name the hub advertises: `lskills-<the id's last 8>.local`.
pub fn advertised_host(hub_id: &str) -> String {
    format!("lskills-{}.local", &hub_id[hub_id.len().saturating_sub(8)..])
}

/// Bonjour: `_lskills._tcp`, the Mac's name, TXT `hub=<id>`, `proto=1`.
fn advertise(name: &str, hub_id: &str, port: u16, tls_port: Option<u16>) -> Result<(mdns_sd::ServiceDaemon, String), mdns_sd::Error> {
    let d = mdns_sd::ServiceDaemon::new()?;
    let host = format!("{}.", advertised_host(hub_id));
    // `tls=<port>`: advertised, not trusted (the pin is).
    let mut props = vec![("hub", hub_id.to_string()), ("proto", PROTOCOL.to_string())];
    if let Some(p) = tls_port {
        props.push(("tls", p.to_string()));
    }
    let info = mdns_sd::ServiceInfo::new(SERVICE_TYPE, name, &host, "", port, &props[..])?.enable_addr_auto();
    let full = info.get_fullname().to_string();
    d.register(info)?;
    Ok((d, full))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

/// Plain HTTP's front: connections at once (one more is closed at once)
/// and how long one may be idle, as `TlsOptions::new` has for HTTPS.
const FRONT_CONNECTIONS: usize = 16;
const FRONT_IDLE: Duration = Duration::from_secs(120);

/// Waiting requests, per server, past the busy workers.
const QUEUE: usize = 16;

/// Serve `server`'s requests on `workers` threads. The accept thread
/// only hands each request on; past `QUEUE` waiting it answers 503
/// `busy` itself (a small answer, which the device takes as "try
/// later"). A handler that panics loses its request, not its worker.
/// The returned thread ends only after every worker has: joining it (as
/// `shutdown` does) waits for the requests being handled, as joining the
/// one thread did before.
fn serve_with_workers(name: &str, server: Arc<Server>, shared: Arc<Shared>, via: Via, workers: usize) -> std::io::Result<JoinHandle<()>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Request>(QUEUE);
    let rx = Arc::new(Mutex::new(rx));
    let mut pool = Vec::new();
    for i in 0..workers.max(1) {
        let (rx, shared) = (rx.clone(), shared.clone());
        pool.push(std::thread::Builder::new().name(format!("{name}-{i}")).spawn(move || {
            loop {
                // The queue's lock is held only to take one request.
                let next = match rx.lock() {
                    Ok(r) => r.recv(),
                    Err(_) => return,
                };
                let Ok(req) = next else { return };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&shared, req, via)));
            }
        })?);
    }
    std::thread::Builder::new().name(name.into()).spawn(move || {
        for req in server.incoming_requests() {
            if let Err(std::sync::mpsc::TrySendError::Full(req)) = tx.try_send(req) {
                error(req, 503, "busy", "the Mac is busy; try again shortly");
            }
        }
        // No more requests: the workers end once the queue is empty.
        drop(tx);
        for w in pool {
            let _ = w.join();
        }
    })
}

/// One of the hub's locks, taken again if a handler panicked holding it
/// (that request was answered 500, by tiny_http, as its `Request` was
/// dropped): what's behind each is whole after a panic. The pairing code,
/// the link and the rate table are set or replaced in one step; the
/// database is rolled back (`db`); the hub's log keeps nothing of a
/// panicked push (`learning_skills_hub::lock`).
fn relock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| {
        m.clear_poison();
        p.into_inner()
    })
}

/// The database, locked. After a handler panicked holding it, a
/// transaction it left open is rolled back first: nothing half-done is
/// seen or kept, and the next write isn't refused ("within a
/// transaction").
fn db(s: &Shared) -> std::sync::MutexGuard<'_, Connection> {
    s.db.lock().unwrap_or_else(|p| {
        s.db.clear_poison();
        let c = p.into_inner();
        if !c.is_autocommit() {
            let _ = c.execute_batch("ROLLBACK");
        }
        c
    })
}

/// Check the code in `slot` and, if it's right, use it up, under one
/// lock: a code pairs one device however many send it at once, and each
/// wrong try is counted once.
fn take_if<C>(slot: &Mutex<Option<C>>, check: impl FnOnce(&mut C) -> bool) -> bool {
    let mut g = relock(slot);
    let ok = g.as_mut().is_some_and(check);
    if ok {
        *g = None;
    }
    ok
}

#[cfg(test)]
mod take_if_tests {
    use super::take_if;
    use crate::pairing::{Code, MAX_TRIES};
    use std::sync::{Arc, Barrier, Mutex};

    fn race(slot: &Arc<Mutex<Option<Code>>>, guesses: Vec<String>) -> usize {
        let go = Arc::new(Barrier::new(guesses.len()));
        let tries: Vec<_> = guesses
            .into_iter()
            .map(|g| {
                let (slot, go) = (slot.clone(), go.clone());
                std::thread::spawn(move || {
                    go.wait();
                    take_if(&slot, |c| c.check(&g))
                })
            })
            .collect();
        tries.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count()
    }

    /// The right code, checked by eight at once: one gets it.
    #[test]
    fn a_code_checked_by_several_at_once_pairs_one() {
        for round in 0..50 {
            let code = Code::new();
            let right = code.code.clone();
            let slot = Arc::new(Mutex::new(Some(code)));
            assert_eq!(race(&slot, vec![right; 8]), 1, "round {round}");
            assert!(slot.lock().unwrap().is_none(), "used up");
        }
    }

    /// Wrong codes at once each use one try: one fewer than the limit
    /// leaves the code good, the limit uses it up.
    #[test]
    fn wrong_codes_at_once_each_use_one_try() {
        for (wrong, still_good) in [(MAX_TRIES as usize - 1, true), (MAX_TRIES as usize, false)] {
            let code = Code::new();
            let right = code.code.clone();
            let bad = if right == "000000" { "111111" } else { "000000" }.to_string();
            let slot = Arc::new(Mutex::new(Some(code)));
            assert_eq!(race(&slot, vec![bad; wrong]), 0);
            assert_eq!(take_if(&slot, |c| c.check(&right)), still_good, "{wrong} wrong");
        }
    }
}

fn reply(mut req: Request, status: u16, body: Value, extra: &[(&str, String)]) {
    let mut r = Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json"))
        .with_header(header(PROTOCOL_HEADER, &PROTOCOL.to_string()));
    for (k, v) in extra {
        r = r.with_header(header(k, v));
    }
    // A refusal of a long body, maybe unread (too big, no token). Left to
    // tiny_http, the rest is thrown away after the answer into a buffer
    // the size of what's left, allocated again for every read: macOS
    // zeroes a reused block, so each such connection held its whole
    // announced length in memory (measured: 16 refused 20 MiB bodies, 1
    // MiB sent on each, took the hub from 9 to 331 MB). So it's thrown
    // away here first, through a small buffer, then answered, and on a
    // thread of its own, so no worker waits for a device that never sends
    // it (at most `MAX_DRAINS`; past it, on the worker). The device hears
    // the refusal once its body is in, or the front cuts it off at its
    // body deadline; ours send the whole body before reading the answer.
    if status >= 400 && req.body_length().is_some_and(|n| n > DRAIN_AFTER) {
        let discard = |req: &mut Request| {
            let _ = std::io::copy(&mut req.as_reader().take(crate::MAX_ANNOUNCED_BODY), &mut std::io::sink());
        };
        if take_drain() {
            std::thread::spawn(move || {
                discard(&mut req);
                let _ = req.respond(r);
                DRAINS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            });
            return;
        }
        discard(&mut req);
    }
    let _ = req.respond(r);
}

/// A refused body longer than this is thrown away off the workers.
const DRAIN_AFTER: usize = 64 << 10;
/// Refused bodies being thrown away at once, at most.
const MAX_DRAINS: usize = 32;
static DRAINS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn take_drain() -> bool {
    use std::sync::atomic::Ordering;
    if DRAINS.fetch_add(1, Ordering::SeqCst) >= MAX_DRAINS {
        DRAINS.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    true
}

/// How long a device waits after the hub's full disk: no use trying
/// every round.
const DISK_FULL_RETRY_SECS: u64 = 300;

/// How long a refusal is said on the Mac's card: twice the wait, so a
/// device that doesn't come back can't keep it there.
const DISK_FULL_SHOWN: Duration = Duration::from_secs(2 * DISK_FULL_RETRY_SECS);

/// A device's write failed with `words`: the full disk is kept for the
/// Mac's card.
fn note_refusal(s: &Shared, device: &str, words: &str) {
    if words == learning_skills_sync::HUB_DISK_FULL {
        relock(&s.disk_full).insert(device.to_string(), Instant::now());
    }
}

/// A device's write was stored: its full-disk refusal, if any, is over.
fn note_stored(s: &Shared, device: &str) {
    relock(&s.disk_full).remove(device);
}

fn error(req: Request, status: u16, code: &str, message: &str) {
    // A 500's own words (the database's, a file's) never go out: they can
    // name tables or files. They go to standard error; the answer says
    // "server error", its code as it was. The full disk is our own
    // sentence: 507 "disk_full", paced by Retry-After (owner,
    // 2026-12-22). An older device reads any 5xx as "busy", as before.
    if status == 500 && message == learning_skills_sync::HUB_DISK_FULL {
        let body = json!({ "error": "disk_full", "message": message });
        return reply(req, 507, body, &[("Retry-After", DISK_FULL_RETRY_SECS.to_string())]);
    }
    let message = if status == 500 {
        eprintln!("hub: {code}: {}", learning_skills_store::for_log(message));
        "server error"
    } else {
        message
    };
    reply(req, status, json!({ "error": code, "message": message }), &[]);
}

fn header_of(req: &Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// How a request reached the handler.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Via {
    Http,
    /// Through the TLS front (the loopback server behind it).
    Tls,
}

fn handle(s: &Arc<Shared>, mut req: Request, via: Via) {
    if header_of(&req, PROTOCOL_HEADER).is_some_and(|v| v.trim() != PROTOCOL.to_string()) {
        return error(req, 426, "upgrade_required", "this hub speaks protocol 1");
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let method = req.method().clone();
    match (method, path) {
        (Method::Get, "/v1/hello") => {
            if let Some(wait) = open_limited(s, &req, Open::Hello) {
                return slow_down(req, wait);
            }
            let paired = pairing::list(&db(s)).is_ok_and(|l| !l.is_empty());
            let mut hello = json!({ "hub_id": s.hub_id, "name": s.name, "protocol": PROTOCOL, "ai": crate::relay::hello_field(&s.relay, paired), "chats": 1, "ai_access": 1, "recordings": 1, "went_back": 1, "files": 1 });
            // Where to upgrade to (advertised, not trusted: the pin is).
            if let Some((port, _)) = s.tls.get() {
                hello["tls"] = json!({ "port": port });
            }
            reply(req, 200, hello, &[])
        }
        (Method::Post, "/v1/pin") => {
            // The upgrade's proof (hub-tls.md §5), asked over TLS before the
            // device has pinned the key: no token in it, so a stranger
            // answering in the Mac's place learns nothing it can use.
            if via != Via::Tls {
                return error(req, 403, "tls_only", "only over TLS");
            }
            let Some(body) = read_json(&mut req) else { return error(req, 400, "bad_request", "expected JSON") };
            let field = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (device_id, nonce) = (field("device_id"), field("nonce"));
            if device_id.is_empty() || device_id.len() > 64 {
                return error(req, 400, "bad_request", "device_id is missing or too long");
            }
            let Some(nonce) = crate::pairlink::nonce_of(&nonce) else { return error(req, 400, "bad_request", "nonce: 43 characters of base64url") };
            // The device looked up first: one that doesn't exist is refused
            // at once and leaves nothing in the rate table (anyone may ask).
            let key = pairing::token_key(&db(s), &device_id);
            let (Some((_, pin)), Ok(Some(key))) = (s.tls.get(), key) else {
                return match open_limited(s, &req, Open::Pin) {
                    Some(wait) => slow_down(req, wait),
                    None => error(req, 401, "unauthorized", "pair again"),
                };
            };
            if let Some(wait) = limited(s, &format!("pin:{device_id}")) {
                return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
            }
            let proof = crate::tls::pin_proof(&key, pin, &nonce, &device_id);
            reply(req, 200, json!({ "proof": crate::pairlink::b64(&proof) }), &[])
        }
        (Method::Post, "/v1/token/rotate") => {
            if via != Via::Tls {
                return error(req, 403, "tls_only", "only over TLS");
            }
            let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
            if let Some(wait) = limited(s, &format!("rotate:{device}")) {
                return slow_down(req, wait);
            }
            match pairing::rotate(&db(s), &device) {
                Ok(token) => reply(req, 200, json!({ "token": token }), &[]),
                Err(e) => {
                    let words = sql_words(&e);
                    note_refusal(s, &device, &words);
                    error(req, 500, "storage", &words)
                }
            }
        }
        (Method::Post, "/v1/pair") => {
            if let Some(wait) = open_limited(s, &req, Open::Pair) {
                return slow_down(req, wait);
            }
            let Some(body) = read_json(&mut req) else { return error(req, 400, "bad_request", "expected JSON") };
            let field = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (code, device_id, device_name) = (field("code"), field("device_id"), field("device_name"));
            if !device_fields_ok(&device_id, &device_name) {
                return error(req, 400, "bad_request", DEVICE_FIELDS);
            }
            // Checked and used up under one lock: the same code sent at
            // once (over HTTP and HTTPS, served side by side) pairs one.
            if !take_if(&s.code, |c| c.check(&code)) {
                return error(req, 401, "bad_code", "wrong or expired code; ask the Mac for a new one");
            }
            let token = pairing::new_token();
            let name = if device_name.is_empty() { "Phone".to_string() } else { device_name };
            if let Err(e) = pairing::add(&db(s), &device_id, &name, &token, false) {
                return error(req, 500, "storage", &sql_words(&e));
            }
            reply(req, 200, json!({ "token": token, "hub_id": s.hub_id, "library_id": s.library_id }), &[])
        }
        (Method::Post, "/v1/pair/link") => {
            // The secret goes only to the pinned key: never over plain HTTP.
            if via != Via::Tls {
                return error(req, 403, "tls_only", "pairing by link is only over TLS");
            }
            if let Some(wait) = open_limited(s, &req, Open::Pair) {
                return slow_down(req, wait);
            }
            let Some(body) = read_json(&mut req) else { return error(req, 400, "bad_request", "expected JSON") };
            let field = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let (secret, device_id, device_name) = (field("secret"), field("device_id"), field("device_name"));
            if !device_fields_ok(&device_id, &device_name) {
                return error(req, 400, "bad_request", DEVICE_FIELDS);
            }
            let ok = crate::pairlink::secret_of(&secret).is_some_and(|sec| take_if(&s.link, |c| c.check(&sec)));
            if !ok {
                return error(req, 401, "bad_code", "this pairing code is used, expired or wrong; show a new one on the Mac");
            }
            let token = pairing::new_token();
            let name = if device_name.trim().is_empty() { "Phone".to_string() } else { device_name };
            if let Err(e) = pairing::add(&db(s), &device_id, &name, &token, true) {
                return error(req, 500, "storage", &sql_words(&e));
            }
            reply(req, 200, json!({ "token": token, "hub_id": s.hub_id, "library_id": s.library_id, "name": s.name }), &[])
        }
        (Method::Post, "/v1/changes") => {
            let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
            if let Some(wait) = limited(s, &device) {
                return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
            }
            if req.body_length().is_some_and(|n| n > MAX_BODY_BYTES) {
                return error(req, 413, "too_big", "at most 2 MiB per push");
            }
            // Sent chunked, it's only known too big once read: still 413,
            // so the device keeps that note back and goes on with others.
            let body = match read_json_sized(&mut req) {
                Ok(b) => b,
                Err(BadBody::TooBig) => return error(req, 413, "too_big", "at most 2 MiB per push"),
                Err(BadBody::NotJson) => return error(req, 400, "bad_request", "expected JSON"),
            };
            let Some(list) = body.get("changes").and_then(Value::as_array) else {
                return error(req, 400, "bad_request", "expected {changes: [...]}");
            };
            if list.len() > MAX_PUSH_CHANGES {
                return error(req, 413, "too_big", "at most 100 changes per push");
            }
            let mut changes = Vec::with_capacity(list.len());
            for v in list {
                let c = v.as_str().and_then(Change::from_json);
                match c {
                    Some(c) if c.op.is_chat() && !chat_op_ok(v.as_str().unwrap_or_default(), &c) => {
                        return error(req, 400, "bad_change", "a chat change out of bounds");
                    }
                    Some(c) if c.op.is_ai_access() && !chat_op_ok(v.as_str().unwrap_or_default(), &c) => {
                        return error(req, 400, "bad_change", "an AI-access change out of bounds");
                    }
                    Some(c) => changes.push(c),
                    None => return error(req, 400, "bad_change", "a change this hub can't read"),
                }
            }
            let result = learning_skills_hub::lock(&s.hub).push(&changes);
            match result {
                Ok(r) => {
                    note_stored(s, &device);
                    let stored = changes.len() > r.stale.len();
                    let acked = r.acked.as_ref().map(|(seq, id)| json!({ "seq": seq, "id": id }));
                    reply(req, 200, json!({ "stale": r.stale, "acked": acked }), &[]);
                    if stored {
                        (s.on_push)();
                    }
                }
                Err(e) => {
                    note_refusal(s, &device, &e);
                    error(req, 500, "storage", &e)
                }
            }
        }
        (Method::Get, "/v1/changes") => {
            let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
            if let Some(wait) = limited(s, &device) {
                return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
            }
            let mut limit = 200usize;
            for kv in query.split('&') {
                if let Some(("limit", v)) = kv.split_once('=') {
                    limit = v.parse().unwrap_or(200);
                }
            }
            let Some(from) = learning_skills_hub::cursor_of(query) else { return error(req, 400, "bad_request", "after_id, after_fp, acked: a seq, a change id and a fingerprint") };
            let after = from.after;
            // The cursor is checked against this log first
            // (hub-went-back.md): "start over", or, for an older device
            // past its end, "update this app".
            let checked = learning_skills_hub::lock(&s.hub).check_pull(&from);
            match checked {
                Ok(learning_skills_hub::CursorCheck::Fine) => {}
                Ok(learning_skills_hub::CursorCheck::WentBack) => {
                    // For the Sync card; the answer doesn't wait on it.
                    let _ = pairing::note_went_back(&db(s), &device);
                    let reason = learning_skills_sync::StartOver::WentBack.as_str();
                    return reply(req, 200, json!({ "start_over": { "reason": reason }, "changes": [], "next_cursor": after.unwrap_or(0), "has_more": false }), &[]);
                }
                Ok(learning_skills_hub::CursorCheck::PastEnd) => {
                    return error(req, 426, "upgrade_required", "this hub's history was reset: update this app to keep syncing");
                }
                Err(e) => return error(req, 500, "storage", &e),
            }
            // The payloads as stored: the device reads what it can, and
            // stops at a change from a newer build.
            let result = learning_skills_hub::lock(&s.hub).pull_rows_with_fps(after, limit.clamp(1, PULL_MAX));
            match result {
                Ok((rows, has_more)) => {
                    let next_cursor = rows.last().map_or(after.unwrap_or(0), |r| r.0);
                    if !has_more {
                        let _ = pairing::note_read_to_end(&db(s), &device);
                    }
                    // Each row's log fingerprint, when the hub keeps one
                    // (restore-cursor-check.md): an older device ignores it.
                    let changes: Vec<Value> = rows
                        .iter()
                        .map(|(seq, payload, fp)| {
                            let id = serde_json::from_str::<Value>(payload).ok().and_then(|v| v.get("id").cloned()).unwrap_or(Value::Null);
                            let mut c = json!({ "seq": seq, "id": id, "payload": payload });
                            if let Some(fp) = fp {
                                c["fp"] = json!(fp);
                            }
                            c
                        })
                        .collect();
                    reply(req, 200, json!({ "changes": changes, "next_cursor": next_cursor, "has_more": has_more }), &[])
                }
                Err(e) => error(req, 500, "storage", &e),
            }
        }
        (Method::Get, "/v1/assets") => {
            let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
            if let Some(wait) = limited(s, &device) {
                return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
            }
            let since = param(query, "since").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let limit = param(query, "limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(PULL_MAX).clamp(1, PULL_MAX);
            let rows = assets::list_since(&db(s), since, limit + 1);
            match rows {
                Ok(mut rows) => {
                    let has_more = rows.len() > limit;
                    rows.truncate(limit);
                    let next = rows.last().map_or(since, |(id, _)| *id);
                    let list: Vec<Value> =
                        rows.iter().map(|(_, a)| json!({ "name": a.name, "sha256": a.sha256, "size": a.size })).collect();
                    reply(req, 200, json!({ "assets": list, "next_cursor": next, "has_more": has_more }), &[])
                }
                Err(e) => error(req, 500, "storage", &e.to_string()),
            }
        }
        (m, p) if p.starts_with("/v1/ai/") => ai(s, req, m == Method::Post, p, query, via),
        (Method::Get, p) if p.starts_with("/v1/assets/") => get_asset(s, req, &p["/v1/assets/".len()..], query, via),
        (Method::Put, p) if p.starts_with("/v1/assets/") => put_asset(s, req, &p["/v1/assets/".len()..], via),
        _ => error(req, 404, "not_found", "no such endpoint"),
    }
}

fn param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

/// `%XX` decoded; `None` for a bad escape or bytes that aren't UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The file's name from the URL, decoded and checked, and its path inside
/// its folder (`audio/` for a recording, else `assets/`); or the error to
/// send.
fn asset_path(s: &Shared, raw: &str) -> Result<(String, PathBuf), (u16, String)> {
    let name = percent_decode(raw).ok_or((400, "a badly escaped name".to_string()))?;
    assets::valid_file_name(&name).map_err(|e| (400, e))?;
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let dir = if assets::is_recording(ext) { &s.audio } else { &s.assets };
    let path = assets::file_path_in(dir, &name).ok_or((404, "no such picture".to_string()))?;
    Ok((name, path))
}

const IMMUTABLE: &str = "private, max-age=31536000, immutable";

/// A File block's file named in the URL (`files%2F<name>`, file-sync.md):
/// its wire name and bare name, or why the name is refused. `None`: not a
/// file's name (a picture's or a recording's).
fn file_wire_name(raw: &str) -> Option<Result<(String, String), &'static str>> {
    let name = percent_decode(raw)?;
    let bare = files::from_wire(&name)?.to_string();
    Some(files::valid_name(&bare).map(|()| (name, bare)))
}

fn get_asset(s: &Arc<Shared>, req: Request, raw: &str, query: &str, via: Via) {
    let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
    if let Some(wait) = limited(s, &device) {
        return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
    }
    if let Some(named) = file_wire_name(raw) {
        let (name, bare) = match named {
            Ok(v) => v,
            Err(e) => return error(req, 400, "bad_name", e),
        };
        if param(query, "as").is_some() {
            return error(req, 400, "bad_request", "as: only for pictures");
        }
        // A plain file inside `assets/files/`, never through a link.
        let Some(path) = files::path_in(&s.assets, &bare) else { return error(req, 404, "not_found", "no such file") };
        return send_stored(s, req, &name, &path, "application/octet-stream", true);
    }
    let (name, path) = match asset_path(s, raw) {
        Ok(v) => v,
        Err((st, m)) => return error(req, st, if st == 404 { "not_found" } else { "bad_name" }, &m),
    };
    // Only a plain file (`path_in` already refused links out of the folder).
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return error(req, 404, "not_found", "no such picture");
    }
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    // A recording (up to 200 MiB) is sent from its file, never held.
    if assets::is_recording(&ext) {
        if param(query, "as").is_some() {
            return error(req, 400, "bad_request", "as: only for pictures");
        }
        return send_stored(s, req, &name, &path, assets::mime("m4a"), false);
    }
    let Ok(bytes) = std::fs::read(&path) else { return error(req, 404, "not_found", "no such picture") };
    let (body, content_type) = match param(query, "as") {
        None => (bytes, assets::mime(&ext).to_string()),
        Some("png") => {
            let Some(w) = param(query, "w").and_then(|v| v.parse::<u32>().ok()).filter(|w| (1..=8192).contains(w)) else {
                return error(req, 400, "bad_request", "w: a width of 1 to 8192 pixels");
            };
            if assets::is_svg_ext(&ext) {
                // Drawn by the helper, on a thread of its own.
                return svg_job(s, req, move |s, req| match s.svg.render_on_white(&bytes, w) {
                    Ok(img) => match png_of(&img) {
                        Ok(png) => send_picture(req, png, "image/png"),
                        Err(e) => error(req, 422, "unreadable", &e),
                    },
                    Err(HelperError::Bad(e)) => error(req, 422, "unreadable", &e),
                    Err(HelperError::Unavailable(e)) => try_later(req, &e),
                });
            }
            match as_png(&bytes, w) {
                Ok(png) => (png, "image/png".to_string()),
                Err(e) => return error(req, 422, "unreadable", &e),
            }
        }
        Some(_) => return error(req, 400, "bad_request", "as: only png"),
    };
    send_picture(req, body, &content_type);
}

/// A recording or a File block's file, from its file: its hash recorded
/// when it came (else read through once), its length said, never chunked.
/// A file goes as a download (`attachment`), only what it says.
fn send_stored(s: &Shared, req: Request, name: &str, path: &Path, content_type: &str, attachment: bool) {
    let Ok(file) = std::fs::File::open(path) else { return error(req, 404, "not_found", "no such picture") };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return error(req, 404, "not_found", "no such picture") };
    let recorded = assets::get(&db(s), name).ok().flatten().filter(|a| a.size == Some(len as i64)).and_then(|a| a.sha256);
    let sha = match recorded {
        Some(sha) => sha,
        None => match hash_file(path) {
            Ok(sha) => sha,
            Err(_) => return error(req, 404, "not_found", "no such picture"),
        },
    };
    let mut headers = vec![
        header("Content-Type", content_type),
        header("ETag", &format!("\"{sha}\"")),
        header("X-Sha256", &sha),
        header("Cache-Control", IMMUTABLE),
        header(PROTOCOL_HEADER, &PROTOCOL.to_string()),
        header("X-Content-Type-Options", "nosniff"),
        header("Content-Security-Policy", "sandbox"),
    ];
    if attachment {
        headers.push(header("Content-Disposition", "attachment"));
    }
    let r = Response::new(tiny_http::StatusCode(200), headers, file, Some(len as usize), None).with_chunked_threshold(usize::MAX);
    let _ = req.respond(r);
}

/// A file's SHA-256, read through a small buffer.
fn hash_file(path: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    let mut f = std::fs::File::open(path)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A picture's bytes, with its hash (cached for good: names are never
/// reused).
fn send_picture(req: Request, body: Vec<u8>, content_type: &str) {
    let sha = assets::sha256_hex(&body);
    let r = Response::from_data(body)
        .with_status_code(200)
        .with_header(header("Content-Type", content_type))
        .with_header(header("ETag", &format!("\"{sha}\"")))
        .with_header(header("X-Sha256", &sha))
        .with_header(header("Cache-Control", IMMUTABLE))
        .with_header(header(PROTOCOL_HEADER, &PROTOCOL.to_string()))
        // A stored SVG goes out as it came (the check refuses no script):
        // opened in a browser, it's only what its type says, and runs
        // nothing.
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Content-Security-Policy", "sandbox"));
    let _ = req.respond(r);
}

/// A picture (not an SVG: the helper draws those) as a PNG at most `w`
/// pixels wide: shrunk if wider. Over 40 megapixels it's refused before
/// it's decoded (`decode_limited`); the hub's workers (4) bound how many
/// are decoded at once.
fn as_png(bytes: &[u8], w: u32) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    let img = learning_skills_pictures::decode_limited(bytes)?;
    let img = if img.width() > w { image::DynamicImage::ImageRgba8(learning_skills_pictures::scale_down(img, w)?) } else { img };
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn png_of(img: &image::RgbImage) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// "Try again in a moment": the helper couldn't answer (says nothing
/// about the picture), so the device keeps it and tries again.
fn try_later(req: Request, why: &str) {
    reply(req, 503, json!({ "error": "try_later", "message": format!("pictures can't be read just now ({why})") }), &[("Retry-After", "5".into())]);
}

/// Work for the SVG helper, on a thread of its own so the hub's own
/// thread never waits for it, and without any of the hub's locks held
/// while it does. At most `MAX_SVG_JOBS` at once.
fn svg_job(s: &Arc<Shared>, req: Request, job: impl FnOnce(&Shared, Request) + Send + 'static) {
    use std::sync::atomic::Ordering;
    if s.svg_jobs.fetch_add(1, Ordering::SeqCst) >= MAX_SVG_JOBS {
        s.svg_jobs.fetch_sub(1, Ordering::SeqCst);
        return try_later(req, "busy with other pictures");
    }
    /// The slot given back however the job ends (a panic included).
    struct Slot(Arc<Shared>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.svg_jobs.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let slot = Slot(s.clone());
    std::thread::spawn(move || job(&slot.0, req));
}

fn put_asset(s: &Arc<Shared>, mut req: Request, raw: &str, via: Via) {
    let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
    if let Some(wait) = limited(s, &device) {
        return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
    }
    if let Some(named) = file_wire_name(raw) {
        return match named {
            Ok((name, bare)) => put_file(s, req, &name, &bare),
            Err(e) => error(req, 400, "bad_name", e),
        };
    }
    let (name, path) = match asset_path(s, raw) {
        Ok(v) => v,
        Err((st, m)) => return error(req, st, if st == 404 { "not_found" } else { "bad_name" }, &m),
    };
    let Some(want) = header_of(&req, "X-Sha256").map(|h| h.trim().to_ascii_lowercase()) else {
        return error(req, 400, "bad_request", "X-Sha256 is missing");
    };
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    let max = assets::max_bytes(&ext);
    if req.body_length().is_some_and(|n| n as u64 > max) {
        return error(req, 413, "too_big", &format!("at most {max} bytes"));
    }
    if assets::is_recording(&ext) {
        return put_recording(s, req, &name, &path, &want, max);
    }
    let mut bytes = Vec::new();
    if req.as_reader().take(max + 1).read_to_end(&mut bytes).is_err() {
        return error(req, 400, "bad_request", "the upload was cut off");
    }
    if bytes.len() as u64 > max {
        return error(req, 413, "too_big", &format!("at most {max} bytes"));
    }
    let sha = assets::sha256_hex(&bytes);
    if sha != want {
        return error(req, 400, "bad_hash", "the bytes don't match X-Sha256 (cut off?)");
    }
    if assets::is_svg_ext(&ext) {
        // An SVG is read only by the helper (2c): it must parse with a
        // size there, as `check` asked before. A bad file is
        // `not_a_picture`, as before; a helper that can't answer, "try
        // again", and nothing is kept meanwhile.
        return svg_job(s, req, move |s, req| match s.svg.size(&bytes) {
            Ok(_) => keep_asset(s, req, &device, &name, &path, &sha, &bytes),
            Err(HelperError::Bad(e)) => error(req, 400, "not_a_picture", &format!("not a picture we take ({e})")),
            Err(HelperError::Unavailable(e)) => try_later(req, &e),
        });
    }
    // A recording is checked as one (`not_a_picture` still, the code
    // every device knows; its words say recording).
    if let Err(e) = assets::check_file_as(&bytes, &ext) {
        return error(req, 400, "not_a_picture", &e.to_string());
    }
    keep_asset(s, req, &device, &name, &path, &sha, &bytes);
}

/// A File block's file from a device (up to 50 MB): checked as the server
/// checks it (`files::check_upload`: an allowed kind, content that is what
/// the name says, the name led by its own hash), then written to a hidden
/// file in `assets/files/` and only then given its name. A file there is
/// never replaced, and nothing goes through a link.
fn put_file(s: &Arc<Shared>, mut req: Request, name: &str, bare: &str) {
    let Some(want) = header_of(&req, "X-Sha256").map(|h| h.trim().to_ascii_lowercase()) else {
        return error(req, 400, "bad_request", "X-Sha256 is missing");
    };
    let max = files::MAX_BYTES as u64;
    if req.body_length().is_some_and(|n| n as u64 > max) {
        return error(req, 413, "too_big", &format!("at most {max} bytes"));
    }
    let mut bytes = Vec::new();
    if req.as_reader().take(max + 1).read_to_end(&mut bytes).is_err() {
        return error(req, 400, "bad_request", "the upload was cut off");
    }
    if bytes.len() as u64 > max {
        return error(req, 413, "too_big", &format!("at most {max} bytes"));
    }
    let sha = assets::sha256_hex(&bytes);
    if sha != want {
        return error(req, 400, "bad_hash", "the bytes don't match X-Sha256 (cut off?)");
    }
    if let Err(e) = files::check_upload(bare, &bytes) {
        return error(req, 400, "not_a_file", e);
    }
    let Some(path) = files::dest_in(&s.assets, bare) else { return error(req, 400, "bad_name", "no place for this file") };
    let tmp = path.with_file_name(format!(".upload-{}", uuid::Uuid::new_v4()));
    let written = std::fs::File::create_new(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(&bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return error(req, 500, "storage", &io_words(&e));
    }
    // A link never replaces a file: two uploads at once, the second finds
    // the first.
    let placed = if std::fs::symlink_metadata(&path).is_ok() { Err(std::io::ErrorKind::AlreadyExists.into()) } else { std::fs::hard_link(&tmp, &path) };
    let _ = std::fs::remove_file(&tmp);
    match placed {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let same = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) && std::fs::read(&path).is_ok_and(|b| assets::sha256_hex(&b) == sha);
            if !same {
                return error(req, 409, "conflict", "another file has this name");
            }
        }
        Err(e) => return error(req, 500, "storage", &io_words(&e)),
    }
    if let Err(e) = assets::mark_have(&db(s), name, &sha, bytes.len() as i64) {
        return error(req, 500, "storage", &sql_words(&e));
    }
    reply(req, 200, json!({ "name": name, "sha256": sha }), &[]);
    (s.on_push)();
}

/// An upload's hidden file left over an hour: a crash cut it off.
const CUT_OFF_AFTER: Duration = Duration::from_secs(3600);

/// The hidden files of uploads a crash cut off (`.upload-…`, over
/// `CUT_OFF_AFTER` old) in `dir`, removed; a fresh one may still be
/// another hub's upload under way, and nothing else is touched.
fn remove_cut_off_uploads(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let old = e.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > CUT_OFF_AFTER);
        if old && e.file_name().to_string_lossy().starts_with(".upload-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A recording's upload (up to 200 MiB), never held: written through a
/// small buffer to a hidden file in `audio/`, hashed as it goes; then its
/// size, hash and M4A check (`check_m4a_file`, which reads only the small
/// boxes), and only then given its name, as `keep_asset` does.
fn put_recording(s: &Arc<Shared>, mut req: Request, name: &str, path: &Path, want: &str, max: u64) {
    use sha2::Digest;
    use std::io::Write;
    enum Failed {
        Cut,
        Disk(std::io::Error),
    }
    let dir = path.parent().unwrap_or(&s.audio).to_path_buf();
    let tmp = dir.join(format!(".upload-{}", uuid::Uuid::new_v4()));
    let written = (|| -> Result<(String, u64), Failed> {
        let mut file = std::fs::File::create_new(&tmp).map_err(Failed::Disk)?;
        let mut h = sha2::Sha256::new();
        let mut from = req.as_reader().take(max + 1);
        let mut buf = vec![0u8; 64 << 10];
        let mut size = 0u64;
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Failed::Cut),
            };
            h.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(Failed::Disk)?;
            size += n as u64;
        }
        // On the disk before it has its name and is marked `have`: after a
        // power cut a short file under its name would never come again.
        file.sync_all().map_err(Failed::Disk)?;
        Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), size))
    })();
    let fail = |req: Request, status: u16, code: &str, message: &str| {
        let _ = std::fs::remove_file(&tmp);
        error(req, status, code, message)
    };
    let (sha, size) = match written {
        Ok(v) => v,
        Err(Failed::Cut) => return fail(req, 400, "bad_request", "the upload was cut off"),
        Err(Failed::Disk(e)) => return fail(req, 500, "storage", &io_words(&e)),
    };
    if size > max {
        return fail(req, 413, "too_big", &format!("at most {max} bytes"));
    }
    if sha != want {
        return fail(req, 400, "bad_hash", "the bytes don't match X-Sha256 (cut off?)");
    }
    let checked = std::fs::File::open(&tmp).map_err(|_| ()).and_then(|mut f| learning_skills_store::audio::check_m4a_file(&mut f).map_err(|_| ()));
    if checked.is_err() {
        return fail(req, 400, "not_a_picture", &assets::ImageError::NotARecording.to_string());
    }
    // Names are never reused: the same recording again is fine, another
    // is a conflict, and the file there is never replaced (a link never
    // replaces one: two uploads at once, the second finds the first).
    let same = |p: &Path| hash_file(p).is_ok_and(|h| h == sha);
    let placed = if std::fs::symlink_metadata(path).is_ok() { Err(std::io::ErrorKind::AlreadyExists.into()) } else { std::fs::hard_link(&tmp, path) };
    let _ = std::fs::remove_file(&tmp);
    match placed {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !same(path) {
                return error(req, 409, "conflict", "another recording has this name");
            }
        }
        Err(e) => return error(req, 500, "storage", &io_words(&e)),
    }
    if let Err(e) = assets::mark_have(&db(s), name, &sha, size as i64) {
        return error(req, 500, "storage", &sql_words(&e));
    }
    reply(req, 200, json!({ "name": name, "sha256": sha }), &[]);
    (s.on_push)();
}

/// An upload taken: written (unless it's here already), recorded, and the
/// Mac told.
fn keep_asset(s: &Shared, req: Request, device: &str, name: &str, path: &std::path::Path, sha: &str, bytes: &[u8]) {
    // Names are never reused: the same picture again is fine, another is
    // a conflict, and the file there is never replaced.
    if std::fs::symlink_metadata(path).is_ok() {
        let same = std::fs::read(path).is_ok_and(|b| assets::sha256_hex(&b) == sha);
        if !same {
            return error(req, 409, "conflict", "another picture has this name");
        }
    } else {
        // Written under a hidden name, then linked to its own: a
        // half-written file never has the picture's name, and a link
        // never replaces a file there (two uploads of one name at once,
        // on SVG threads: the second finds the first).
        let tmp = path.parent().unwrap_or(&s.assets).join(format!(".upload-{}", uuid::Uuid::new_v4()));
        // On the disk before it has its name (as a recording's).
        let written = std::fs::File::create_new(&tmp).and_then(|mut f| {
            use std::io::Write;
            f.write_all(bytes)?;
            f.sync_all()
        });
        let placed = written.and_then(|_| std::fs::hard_link(&tmp, path));
        let _ = std::fs::remove_file(&tmp);
        match placed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::read(path).is_ok_and(|b| assets::sha256_hex(&b) == sha) {
                    return error(req, 409, "conflict", "another picture has this name");
                }
            }
            Err(e) => {
                let words = io_words(&e);
                note_refusal(s, device, &words);
                return error(req, 500, "storage", &words);
            }
        }
    }
    let marked = assets::mark_have(&db(s), name, sha, bytes.len() as i64);
    if let Err(e) = marked {
        let words = sql_words(&e);
        note_refusal(s, device, &words);
        return error(req, 500, "storage", &words);
    }
    note_stored(s, device);
    reply(req, 200, json!({ "name": name, "sha256": sha }), &[]);
    // The Mac redraws a note waiting for this picture.
    (s.on_push)();
}

/// A file's error as a 500's words: a full disk as `HUB_DISK_FULL`, the
/// one 500 whose words go out (`error`), so a device can tell it.
fn io_words(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::StorageFull { learning_skills_sync::HUB_DISK_FULL.into() } else { e.to_string() }
}

/// SQLite's error as a 500's words, its full disk as the hub's
/// (`HUB_DISK_FULL`), as the hub's own storage says it.
fn sql_words(e: &rusqlite::Error) -> String {
    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) { learning_skills_sync::HUB_DISK_FULL.into() } else { e.to_string() }
}

/// The AI relay's endpoints (`relay`).
fn ai(s: &Shared, mut req: Request, post: bool, path: &str, query: &str, via: Via) {
    use crate::relay::{self, Route, StartError};
    let Some(device) = authorize(s, &req, via) else { return unauthorized(s, req) };
    if let Some(wait) = limited(s, &device) {
        return reply(req, 429, json!({ "error": "slow_down", "message": "too many requests" }), &[("Retry-After", wait.to_string())]);
    }
    let Some(route) = relay::route(post, path) else { return error(req, 404, "not_found", "no such endpoint") };
    let Some(ai) = s.relay.ai.clone().filter(|a| a.provider().is_some()) else {
        return error(req, 403, "relay_off", "this Mac's AI is off for your iPhone");
    };
    let mac_busy = |req| error(req, 503, "mac_busy", "your Mac is busy; try again in a moment");
    // A body, if there's one to read (stop's may be empty).
    let mut body = || -> Result<Value, (u16, &'static str, String)> {
        if req.body_length().is_some_and(|n| n > MAX_BODY_BYTES) {
            return Err((413, "too_big", "too big".into()));
        }
        let mut buf = Vec::new();
        req.as_reader().take(MAX_BODY_BYTES as u64 + 1).read_to_end(&mut buf).map_err(|_| (400, "bad_request", "unreadable".to_string()))?;
        if buf.len() > MAX_BODY_BYTES {
            return Err((413, "too_big", "too big".into()));
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            return Ok(json!({}));
        }
        serde_json::from_slice(&buf).map_err(|_| (400, "bad_request", "expected JSON".to_string()))
    };
    match route {
        Route::Turns => {
            let b = match body() {
                Ok(b) => b,
                Err((st, code, m)) => return error(req, st, code, &m),
            };
            let (message, note, line) = match relay::turn_body(&b) {
                Ok(v) => v,
                Err((code, m)) => return error(req, if code == "too_big" { 413 } else { 400 }, code, &m),
            };
            match ai.start(&device, message, note, line) {
                Ok(n) => reply(req, 200, json!({ "turn": n }), &[]),
                Err(StartError::Busy) => error(req, 409, "busy", "Your Mac is answering something else; try again in a moment."),
                Err(StartError::Off) => error(req, 403, "relay_off", "this Mac's AI is off for your iPhone"),
                Err(StartError::MacBusy) => mac_busy(req),
                Err(StartError::Gone) => error(req, 410, "chat_gone", "This chat was deleted on your Mac."),
                Err(StartError::Taken) => error(req, 409, "line_conflict", "This line doesn't match the one on your Mac; sync, then send it again."),
                Err(StartError::Answered) => error(req, 409, "answered", "Your Mac already answered this; the answer comes with the next sync."),
                Err(StartError::Behind) => error(req, 409, "behind", "This chat has newer lines on your Mac; sync, then send it again."),
                Err(StartError::FarAhead) => error(req, 400, "clock", "The phone's clock looks wrong: check the date and time in Settings."),
                Err(StartError::NotForPhone { local: false }) => error(
                    req,
                    403,
                    "ai_not_for_phone",
                    "Your Mac's AI is OpenRouter, which can't answer for the iPhone yet. To use it from the phone, choose Claude or Ollama in Settings \u{203A} AI.",
                ),
                Err(StartError::NotForPhone { local: true }) => error(
                    req,
                    403,
                    "ai_not_for_phone",
                    "Your Mac's AI runs only on the Mac, and can't answer for the iPhone yet. To use it from the phone, choose Claude or Ollama in Settings \u{203A} AI.",
                ),
                Err(StartError::NoAi) => error(req, 403, "no_ai", "This Mac has no AI set up: choose one in Settings \u{203A} AI."),
                Err(StartError::NotReady) => error(req, 409, "chats_not_ready", "Your Mac's chats aren't set up for syncing yet; update the app on your Mac."),
            }
        }
        Route::Events(n) => {
            let Some(log) = ai.log(&device, n) else { return error(req, 404, "not_found", "no such turn") };
            let after = param(query, "after").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            if !relay::take_waiter(&s.relay.waiters) {
                let (list, done) = log.after(after, Duration::ZERO);
                return reply(req, 200, relay::events_json(&list, done), &[]);
            }
            // The wait, on a thread of its own: never the hub's.
            let (waiters, wait) = (s.relay.waiters.clone(), s.relay.poll_wait);
            std::thread::spawn(move || {
                let (list, done) = log.after(after, wait);
                reply(req, 200, relay::events_json(&list, done), &[]);
                waiters.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            });
        }
        Route::Stop(n) => {
            if let Err((st, code, m)) = body() {
                return error(req, st, code, &m);
            }
            match ai.stop(&device, n) {
                Ok(true) => reply(req, 200, json!({}), &[]),
                Ok(false) => error(req, 404, "not_found", "no such turn"),
                Err(_) => mac_busy(req),
            }
        }
        Route::Ask(id) => {
            let b = match body() {
                Ok(b) => b,
                Err((st, code, m)) => return error(req, st, code, &m),
            };
            let yes = match relay::ask_body(&b) {
                Ok(y) => y,
                Err((code, m)) => return error(req, 400, code, &m),
            };
            match ai.answer(&device, id, yes) {
                Ok(true) => reply(req, 200, json!({}), &[]),
                Ok(false) => error(req, 410, "gone", "that question was already answered"),
                Err(_) => mac_busy(req),
            }
        }
    }
}

const DEVICE_FIELDS: &str = "device_id (1 to 64 bytes) or device_name (at most 200) is missing, too long, or holds a control or direction character";

/// A pairing device's id and name, as both pairings take them: an id of
/// 1 to 64 bytes and a name of at most 200, neither with a control
/// character or a bidi control (a name shown in the Mac's list can't be
/// made to read as another). Other invisible characters, such as the
/// joiner inside an emoji, are fine.
fn device_fields_ok(device_id: &str, device_name: &str) -> bool {
    let bidi = |c: char| matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let clean = |s: &str| !s.chars().any(|c| c.is_control() || bidi(c));
    (1..=64).contains(&device_id.len()) && device_name.len() <= 200 && clean(device_id) && clean(device_name)
}

fn read_json(req: &mut Request) -> Option<Value> {
    read_json_sized(req).ok()
}

/// Why a body wasn't read as JSON.
enum BadBody {
    /// Over `MAX_BODY_BYTES`, however it came (a chunked body has no
    /// Content-Length to refuse it by first).
    TooBig,
    NotJson,
}

fn read_json_sized(req: &mut Request) -> Result<Value, BadBody> {
    let mut buf = Vec::new();
    req.as_reader().take(MAX_BODY_BYTES as u64 + 1).read_to_end(&mut buf).map_err(|_| BadBody::NotJson)?;
    if buf.len() > MAX_BODY_BYTES {
        return Err(BadBody::TooBig);
    }
    serde_json::from_slice(&buf).map_err(|_| BadBody::NotJson)
}

/// A chat op (8a) within its limits (`Op::check`) and with exactly its
/// own fields: an unknown one (say `claude_session`) is refused, not
/// dropped on the way in.
fn chat_op_ok(raw: &str, c: &Change) -> bool {
    let sent = serde_json::from_str::<Value>(raw).ok().and_then(|v| v.get("op").cloned());
    c.op.check().is_ok() && sent.is_some() && sent == serde_json::to_value(&c.op).ok()
}

fn authorize(s: &Shared, req: &Request, via: Via) -> Option<String> {
    let h = header_of(req, "Authorization")?;
    let token = h.strip_prefix("Bearer ")?.trim();
    pairing::check_token(&db(s), token, via == Via::Tls).ok().flatten()
}

/// Seconds to wait, if this device is over its rate. Only ever asked
/// for paired devices (after `authorize`, or `/v1/pin`'s lookup), so the
/// table holds at most two entries per paired device.
fn limited(s: &Shared, device: &str) -> Option<u64> {
    let mut rate = relock(&s.rate);
    let e = rate.entry(device.to_string()).or_insert((Instant::now(), 0));
    if e.0.elapsed() >= Duration::from_secs(1) {
        *e = (Instant::now(), 0);
    }
    e.1 += 1;
    (e.1 > RATE_PER_SEC).then_some(1)
}

#[cfg(test)]
#[path = "server_link_tests.rs"]
mod link_tests;

#[cfg(test)]
#[path = "server_open_tests.rs"]
mod open_tests;

#[cfg(test)]
#[path = "server_poison_tests.rs"]
mod poison_tests;
