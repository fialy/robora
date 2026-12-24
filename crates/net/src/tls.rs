//! TLS to the Mac's hub on the local network (docs/design/hub-tls.md).
//!
//! What a device trusts is the Mac's **key**, not a certificate: the
//! SHA-256 of its SubjectPublicKeyInfo, the pin. Names and dates aren't
//! checked, so a new address or a renewed certificate change nothing; the
//! handshake's signature is checked, so only the holder of the key passes.
//!
//! The client side (`Pin`, the verifier) builds everywhere. The Mac's side
//! (its key, the TLS front beside the HTTP hub) needs the `server` feature.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a pinned device says when the Mac's key isn't the one it paired
/// with. It sends nothing, not even its token, and never takes a new key
/// by itself.
pub const IDENTITY_CHANGED: &str = "This Mac's identity changed. If you set up a new Mac or reset its keys, pair again; otherwise someone may be imitating it.";

/// The SHA-256 of a key's SubjectPublicKeyInfo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pin(pub [u8; 32]);

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pin({})", self.short())
    }
}

impl Pin {
    /// The pin of the key in a certificate (DER).
    pub fn of_certificate(der: &[u8]) -> Result<Pin, String> {
        let der = CertificateDer::from(der);
        let cert = rustls::server::ParsedCertificate::try_from(&der).map_err(|e| e.to_string())?;
        Ok(Pin::of_spki(cert.subject_public_key_info().as_ref()))
    }

    /// The pin of a SubjectPublicKeyInfo (DER).
    pub fn of_spki(spki: &[u8]) -> Pin {
        Pin(Sha256::digest(spki).into())
    }

    /// As stored and sent: 43 characters of unpadded base64url.
    pub fn to_text(&self) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.0)
    }

    /// From `to_text`'s form, exactly: anything else is `None`.
    pub fn from_text(s: &str) -> Option<Pin> {
        use base64::Engine as _;
        if s.len() != 43 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return None;
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s).ok()?;
        let pin = Pin(bytes.try_into().ok()?);
        // One spelling only (the last character's spare bits are zero).
        (pin.to_text() == s).then_some(pin)
    }

    /// For people: the first 16 hex digits in four groups, `3f2a 91c0 7b44 e1d8`.
    pub fn short(&self) -> String {
        let hex: String = self.0[..8].iter().map(|b| format!("{b:02x}")).collect();
        hex.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(" ")
    }
}

#[allow(deprecated)] // ring, as the rest of the client (see client.rs)
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts exactly the key `pin`, whatever the certificate's names and
/// dates; the handshake's signature must still be made with that key.
/// Remembers a refused key, so the caller can say "identity changed"
/// rather than "offline".
#[derive(Debug)]
pub(crate) struct PinnedVerifier {
    pin: Pin,
    algorithms: WebPkiSupportedAlgorithms,
    pub(crate) refused: Arc<AtomicBool>,
}

impl PinnedVerifier {
    pub(crate) fn new(pin: Pin) -> PinnedVerifier {
        PinnedVerifier { pin, algorithms: provider().signature_verification_algorithms, refused: Arc::new(AtomicBool::new(false)) }
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match Pin::of_certificate(end_entity) {
            Ok(p) if p == self.pin => Ok(ServerCertVerified::assertion()),
            _ => {
                self.refused.store(true, Ordering::SeqCst);
                Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
            }
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The upgrade proof (hub-tls.md §5): `HMAC-SHA256(SHA-256(token),
/// "lskills pin v1" ‖ pin ‖ nonce ‖ device_id)`. Only the hub (which keeps
/// the token's hash) and the device (which has the token) can make it, so
/// it ties the key the device sees to the hub it paired with.
pub fn pin_proof(key: &[u8; 32], pin: &Pin, nonce: &[u8; 32], device_id: &str) -> [u8; 32] {
    use hmac::Mac;
    let mut m = <hmac::Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    m.update(PIN_PROOF_DOMAIN);
    m.update(&pin.0);
    m.update(nonce);
    m.update(device_id.as_bytes());
    m.finalize().into_bytes().into()
}

pub const PIN_PROOF_DOMAIN: &[u8] = b"lskills pin v1";

/// Accepts any key, noting which one the server showed; the handshake's
/// signature must still be made with it. Only for the upgrade's first
/// step (`client::upgrade`), which sends no secret and checks the key
/// against the hub's proof before anything else goes.
#[derive(Debug)]
struct RecordingVerifier {
    algorithms: WebPkiSupportedAlgorithms,
    seen: Arc<std::sync::Mutex<Option<Pin>>>,
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let pin = Pin::of_certificate(end_entity).map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        *self.seen.lock().unwrap() = Some(pin);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// A config for the upgrade's first step: any key, the one seen noted.
pub(crate) fn recording_config() -> (Arc<rustls::ClientConfig>, Arc<std::sync::Mutex<Option<Pin>>>) {
    let seen = Arc::new(std::sync::Mutex::new(None));
    let verifier = Arc::new(RecordingVerifier { algorithms: provider().signature_verification_algorithms, seen: seen.clone() });
    let config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default versions")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    (Arc::new(config), seen)
}

/// A client config that trusts only the key `pin`; the flag is set when a
/// server showed another key.
pub(crate) fn pinned_config(pin: Pin) -> (Arc<rustls::ClientConfig>, Arc<AtomicBool>) {
    let verifier = Arc::new(PinnedVerifier::new(pin));
    let refused = verifier.refused.clone();
    let config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default versions")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    (Arc::new(config), refused)
}

#[cfg(feature = "server")]
pub use server::{HubKey, KeyStore, TlsOptions, is_key_error};

#[cfg(feature = "server")]
pub(crate) use server::{Front, Rules, loopback};

#[cfg(feature = "server")]
mod server {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use crate::framer::{BodyLimits, Framer};

    /// Where the Mac's key is kept when it isn't a file: the Keychain
    /// (hub-tls.md §1). The key is the Mac's identity to every pinned
    /// device, so a store that can't say is an error, never "no key".
    pub trait KeyStore: Send + Sync {
        /// The key's bytes; `None` only when there is no key yet.
        fn get(&self) -> std::io::Result<Option<Vec<u8>>>;
        /// Keep a new key; `AlreadyExists` if one is there already.
        fn put(&self, der: &[u8]) -> std::io::Result<()>;
    }

    /// The hub's TLS port, beside its HTTP one.
    pub struct TlsOptions {
        /// The Mac's key (PKCS#8 DER). Made on first start, then the same
        /// for good: it is the Mac's identity to every pinned device. A
        /// file in tests and sandbox builds, unless `key_store` is set.
        pub key_path: PathBuf,
        /// The Keychain, in the Mac app: then `key_path` isn't used.
        pub key_store: Option<Arc<dyn KeyStore>>,
        /// Try this port first; 0: any.
        pub port: u16,
        /// Connections at once; one more is closed at once.
        pub max_connections: usize,
        /// A client that hasn't finished its handshake by then is cut off.
        pub handshake_timeout: Duration,
        /// A connection idle this long is closed.
        pub idle_timeout: Duration,
    }

    impl TlsOptions {
        pub fn new(key_path: PathBuf) -> TlsOptions {
            TlsOptions { key_path, key_store: None, port: 0, max_connections: 16, handshake_timeout: Duration::from_secs(10), idle_timeout: Duration::from_secs(120) }
        }

        /// The key in `store` (the Keychain), made there on first start.
        pub fn in_store(store: Arc<dyn KeyStore>) -> TlsOptions {
            TlsOptions { key_store: Some(store), ..TlsOptions::new(PathBuf::new()) }
        }
    }

    /// Why the hub's key couldn't be had (`HubKey::of`).
    #[derive(Debug)]
    struct KeyError(String);

    impl std::fmt::Display for KeyError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for KeyError {}

    /// The hub didn't start because its key couldn't be had (the Keychain
    /// said no, or what's kept isn't a key), not for another reason.
    pub fn is_key_error(e: &std::io::Error) -> bool {
        e.get_ref().is_some_and(|inner| inner.is::<KeyError>())
    }

    /// The Mac's key.
    pub struct HubKey {
        key: rcgen::KeyPair,
    }

    impl HubKey {
        /// The key in `path`, or a new one written there (0600) if there's
        /// no file. A file that can't be read as a key is an error and is
        /// left as it is: replacing it would change the Mac's identity.
        pub fn load_or_create(path: &Path) -> std::io::Result<HubKey> {
            match std::fs::read(path) {
                Ok(bytes) => HubKey::from_der(&bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let key = rcgen::KeyPair::generate().map_err(std::io::Error::other)?;
                    let mut o = std::fs::OpenOptions::new();
                    o.write(true).create_new(true);
                    #[cfg(unix)]
                    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
                    match o.open(path) {
                        Ok(mut f) => {
                            f.write_all(&key.serialize_der())?;
                            f.sync_all()?;
                            Ok(HubKey { key })
                        }
                        // Made meanwhile by another start: that one.
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => HubKey::from_der(&std::fs::read(path)?),
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(e),
            }
        }

        /// The key in `store`, or a new one put there if it has none. A
        /// store that fails, or holds something that isn't a key, is an
        /// error and nothing new is put: that would change the Mac's
        /// identity.
        pub fn load_or_create_in(store: &dyn KeyStore) -> std::io::Result<HubKey> {
            if let Some(bytes) = store.get()? {
                return HubKey::from_der(&bytes);
            }
            let key = rcgen::KeyPair::generate().map_err(std::io::Error::other)?;
            match store.put(&key.serialize_der()) {
                Ok(()) => Ok(HubKey { key }),
                // Made meanwhile by another start: that one.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match store.get()? {
                    Some(bytes) => HubKey::from_der(&bytes),
                    None => Err(e),
                },
                Err(e) => Err(e),
            }
        }

        /// The key from `o`: its store, else its file. Its errors are
        /// marked (`is_key_error`), so a caller can say it was the key.
        pub(crate) fn of(o: &TlsOptions) -> std::io::Result<HubKey> {
            match &o.key_store {
                Some(store) => HubKey::load_or_create_in(store.as_ref()),
                None => HubKey::load_or_create(&o.key_path),
            }
            .map_err(|e| std::io::Error::new(e.kind(), KeyError(e.to_string())))
        }

        fn from_der(bytes: &[u8]) -> std::io::Result<HubKey> {
            rcgen::KeyPair::try_from(bytes)
                .map(|key| HubKey { key })
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "the hub's key file isn't a key; it was left as it is"))
        }

        pub fn pin(&self) -> Pin {
            Pin::of_spki(&self.key.public_key_der())
        }

        /// A self-signed certificate for this key (made at each start; the
        /// pin stays). Names: `lskills-<hub id tail>.local` and `localhost`.
        pub fn certificate(&self, hub_id: &str) -> std::io::Result<Vec<u8>> {
            let tail: String = hub_id.chars().filter(char::is_ascii_alphanumeric).rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
            let mut names = vec!["localhost".to_string()];
            if !tail.is_empty() {
                names.insert(0, format!("lskills-{}.local", tail.to_ascii_lowercase()));
            }
            let mut p = rcgen::CertificateParams::new(names).map_err(std::io::Error::other)?;
            let year = 1970 + (learning_skills_store::now() / 31_556_952) as i32;
            p.not_before = rcgen::date_time_ymd(year - 1, 1, 1);
            p.not_after = rcgen::date_time_ymd(year + 20, 1, 1);
            Ok(p.self_signed(&self.key).map_err(std::io::Error::other)?.der().to_vec())
        }

        pub(crate) fn server_config(&self, hub_id: &str) -> std::io::Result<Arc<rustls::ServerConfig>> {
            let cert = CertificateDer::from(self.certificate(hub_id)?);
            let key = rustls::pki_types::PrivateKeyDer::Pkcs8(self.key.serialize_der().into());
            let config = rustls::ServerConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions()
                .map_err(std::io::Error::other)?
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .map_err(std::io::Error::other)?;
            Ok(Arc::new(config))
        }
    }

    /// TLS in front of the hub's HTTP port: each connection's handshake
    /// done here, then its bytes carried both ways to the hub on this
    /// machine, unchanged.
    pub(crate) struct Front {
        pub(crate) port: u16,
        stop: Arc<AtomicBool>,
        addr: SocketAddr,
        thread: Option<JoinHandle<()>>,
    }

    impl Front {
        pub(crate) fn start(bind: IpAddr, o: &TlsOptions, config: Arc<rustls::ServerConfig>, upstream: SocketAddr, rules: Rules) -> std::io::Result<Front> {
            let rules = Rules { idle: o.idle_timeout, ..rules };
            Front::listen(bind, o.port, o.max_connections, o.handshake_timeout, rules, Some(config), upstream)
        }

        /// The same front for plain HTTP: no handshake, the bytes carried
        /// both ways as they are (once checked, `Gate`), with the same cap
        /// and rules.
        pub(crate) fn plain(bind: IpAddr, port: u16, max: usize, rules: Rules, upstream: SocketAddr) -> std::io::Result<Front> {
            Front::listen(bind, port, max, Duration::ZERO, rules, None, upstream)
        }

        fn listen(bind: IpAddr, port: u16, max: usize, handshake: Duration, rules: Rules, config: Option<Arc<rustls::ServerConfig>>, upstream: SocketAddr) -> std::io::Result<Front> {
            let listener = TcpListener::bind(SocketAddr::new(bind, port)).or_else(|_| TcpListener::bind(SocketAddr::new(bind, 0)))?;
            let addr = listener.local_addr()?;
            let stop = Arc::new(AtomicBool::new(false));
            let active = Arc::new(AtomicUsize::new(0));
            let name = if config.is_some() { "hub-tls" } else { "hub-front" };
            let thread = {
                let stop = stop.clone();
                std::thread::Builder::new().name(name.into()).spawn(move || {
                    for tcp in listener.incoming() {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Ok(mut tcp) = tcp else { continue };
                        if active.load(Ordering::SeqCst) >= max {
                            // Plain HTTP hears "busy, try again" (a phone
                            // would take a bare close for "offline"),
                            // nothing read. TLS can't say it before a
                            // handshake: it's closed, as before.
                            if config.is_none() {
                                let _ = tcp.set_write_timeout(Some(Duration::from_secs(1)));
                                let _ = tcp.write_all(BUSY);
                            }
                            let _ = tcp.shutdown(Shutdown::Both);
                            continue;
                        }
                        active.fetch_add(1, Ordering::SeqCst);
                        let (config, done) = (config.clone(), active.clone());
                        let spawned = std::thread::Builder::new().name(format!("{name}-conn")).spawn(move || {
                            match config {
                                Some(config) => serve(tcp, config, upstream, handshake, rules),
                                None => serve_plain(tcp, upstream, rules),
                            }
                            done.fetch_sub(1, Ordering::SeqCst);
                        });
                        if spawned.is_err() {
                            active.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                })?
            };
            Ok(Front { port: addr.port(), stop, addr, thread: Some(thread) })
        }

        pub(crate) fn stop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wake the accept loop.
            let wake = if self.addr.ip().is_unspecified() { SocketAddr::new(loopback(self.addr.ip()), self.addr.port()) } else { self.addr };
            let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(1));
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    impl Drop for Front {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub(crate) fn loopback(like: IpAddr) -> IpAddr {
        match like {
            IpAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        }
    }

    /// One connection: the handshake within `handshake`, then both ways
    /// until either side closes or it's idle for `idle`.
    fn serve(mut tcp: TcpStream, config: Arc<rustls::ServerConfig>, upstream: SocketAddr, handshake: Duration, rules: Rules) {
        let Ok(mut conn) = rustls::ServerConnection::new(config) else { return };
        let deadline = Instant::now() + handshake;
        while conn.is_handshaking() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || tcp.set_read_timeout(Some(left)).is_err() || tcp.set_write_timeout(Some(left)).is_err() {
                return;
            }
            if conn.complete_io(&mut tcp).is_err() {
                let _ = conn.write_tls(&mut tcp);
                return;
            }
        }
        let Ok(up) = TcpStream::connect_timeout(&upstream, Duration::from_secs(3)) else { return };
        if tcp.set_write_timeout(Some(Duration::from_secs(60))).is_err() {
            return;
        }
        let (Ok(mut up_read), Ok(mut tcp_write)) = (up.try_clone(), tcp.try_clone()) else { return };
        let mut up_write = up;
        // The device's first request may have come with the end of the
        // handshake: it's already decrypted, waiting.
        let mut early = Vec::new();
        drain(&mut conn, &mut early);
        let conn = Arc::new(Mutex::new(conn));
        let ends = Ends::default();

        // The hub to the device: plaintext in, TLS records out; then the
        // front's own last word, if it has one, and the end.
        let back = {
            let conn = conn.clone();
            let tcp_end = tcp.try_clone();
            let ends = ends.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = match up_read.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    let Ok(mut c) = conn.lock() else { break };
                    if c.writer().write_all(&buf[..n]).is_err() {
                        break;
                    }
                    if flush(&mut c, &mut tcp_write).is_err() {
                        break;
                    }
                }
                ends.hub_closed.store(true, Ordering::SeqCst);
                if let Ok(mut c) = conn.lock() {
                    if let Some(word) = ends.last_word() {
                        let _ = c.writer().write_all(&word);
                    }
                    c.send_close_notify();
                    let _ = flush(&mut c, &mut tcp_write);
                }
                // Only the way to the device ends: what it still sends is
                // read (`Gate`), so it hears all this, not a broken pipe.
                if let Ok(t) = tcp_end {
                    let _ = t.shutdown(Shutdown::Write);
                }
            })
        };

        // The device to the hub: TLS records in, plaintext out, through
        // the gate.
        let mut gate = Gate::new(rules, tcp.peer_addr().ok().map(|a| a.ip()));
        gate.forward(&early, &mut up_write, &ends);
        let mut buf = vec![0u8; 64 * 1024];
        let mut plain = Vec::new();
        while let Some(n) = gate.read(&mut tcp, &mut buf, &mut up_write, &ends) {
            if gate.draining() {
                gate.forward(&buf[..n], &mut up_write, &ends);
                continue;
            }
            plain.clear();
            let ok = {
                let Ok(mut c) = conn.lock() else { break };
                let mut input = &buf[..n];
                let mut ok = true;
                while !input.is_empty() && ok {
                    ok = c.read_tls(&mut input).is_ok() && c.process_new_packets().is_ok();
                    drain(&mut c, &mut plain);
                }
                // Alerts and key updates.
                let _ = flush(&mut c, &mut tcp);
                ok
            };
            gate.forward(&plain, &mut up_write, &ends);
            if !ok {
                break;
            }
        }
        let _ = up_write.shutdown(Shutdown::Both);
        let _ = back.join();
        let _ = tcp.shutdown(Shutdown::Both);
    }

    /// Plain HTTP's answer past the cap of connections.
    const BUSY: &[u8] = b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: 63\r\nRetry-After: 2\r\nConnection: close\r\n\r\n{\"error\":\"busy\",\"message\":\"the Mac is busy; try again shortly\"}";

    /// What's still read and thrown away once the hub has gone: the
    /// biggest upload it takes, and a little more.
    const DRAIN_MAX: u64 = learning_skills_store::assets::MAX_BYTES + (1 << 20);

    /// The rules every connection through the front keeps.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Rules {
        /// Quiet this long (between requests), the connection closes.
        pub idle: Duration,
        /// A request's head must be in this long after its first byte (or,
        /// for a connection's first, after the connection or its
        /// handshake); late, the front answers 408 (a head begun) or
        /// closes (nothing came).
        pub head: Duration,
        /// After the hub has gone, or the front has refused a request,
        /// what the device still sends is read and thrown away this long
        /// (and `DRAIN_MAX` bytes) at most, so it hears the answer.
        pub refused_read: Duration,
        /// How long each body may take.
        pub bodies: BodyLimits,
    }

    /// Between a connection's two directions: the hub has closed its
    /// side, and what the front says last (a refusal), sent after
    /// whatever the hub said.
    #[derive(Clone, Default)]
    struct Ends {
        hub_closed: Arc<AtomicBool>,
        word: Arc<Mutex<Option<Vec<u8>>>>,
    }

    impl Ends {
        fn last_word(&self) -> Option<Vec<u8>> {
            self.word.lock().ok().and_then(|mut w| w.take())
        }
    }

    /// What a device sends, on its way to the hub (decrypted, for TLS):
    /// each request checked and framed (`Framer`), each body in by its
    /// deadline. A request refused, or a body late, the hub's side is
    /// closed and the front answers (400, 408) once the hub's own answers
    /// are out; then, as once the hub has gone, what the device still
    /// sends is thrown away for a while.
    struct Gate {
        framer: Framer,
        rules: Rules,
        /// Throwing away since, and how much so far.
        drain: Option<(Instant, u64)>,
        /// Until the first byte: when the connection began.
        opened: Option<Instant>,
    }

    /// Why the front stops waiting.
    #[derive(PartialEq, Debug)]
    enum Over {
        /// A body, or a begun head, late: 408.
        Late,
        /// Done: close (nothing came, or the drain is over).
        Close,
    }

    impl Gate {
        /// `peer`: the device's address, told to the hub with each request.
        fn new(rules: Rules, peer: Option<std::net::IpAddr>) -> Gate {
            Gate { framer: Framer::new(rules.bodies, peer), rules, drain: None, opened: Some(Instant::now()) }
        }

        fn draining(&self) -> bool {
            self.drain.is_some()
        }

        fn start_drain(&mut self) {
            if self.drain.is_none() {
                self.drain = Some((Instant::now(), 0));
            }
        }

        /// How long the next read may wait, or why not at all.
        fn wait(&self) -> Result<Duration, Over> {
            let now = Instant::now();
            if let Some((since, drained)) = self.drain {
                let left = self.rules.refused_read.saturating_sub(now - since);
                return if left.is_zero() || drained > DRAIN_MAX { Err(Over::Close) } else { Ok(left.min(self.rules.idle)) };
            }
            // A body's deadline, or a head's (from its first byte, or for
            // the first request from the connection); else the idle time.
            let due = self.framer.due().or_else(|| self.framer.head_at().or(self.opened).map(|t| t + self.rules.head));
            match due {
                Some(due) if due <= now => Err(if self.framer.due().is_some() || self.framer.in_head() { Over::Late } else { Over::Close }),
                Some(due) => Ok((due - now).min(self.rules.idle)),
                None => Ok(self.rules.idle),
            }
        }

        /// The next bytes from the device into `buf`: how many (`None`:
        /// the connection is done). A late body is cut off on the way.
        fn read(&mut self, tcp: &mut TcpStream, buf: &mut [u8], up: &mut TcpStream, ends: &Ends) -> Option<usize> {
            loop {
                if ends.hub_closed.load(Ordering::SeqCst) {
                    self.start_drain();
                }
                let wait = match self.wait() {
                    Ok(wait) => wait,
                    Err(Over::Late) => {
                        self.cut(answer(408, "too_slow", "the request came too slowly; send it again"), up, ends);
                        continue;
                    }
                    Err(Over::Close) => return None,
                };
                if tcp.set_read_timeout(Some(wait)).is_err() {
                    return None;
                }
                match tcp.read(buf) {
                    Ok(0) => return None,
                    Ok(n) => return Some(n),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) && self.wait().is_err() => continue,
                    Err(_) => return None,
                }
            }
        }

        /// `data` from the device: on to the hub, or refused, or thrown
        /// away.
        fn forward(&mut self, data: &[u8], up: &mut TcpStream, ends: &Ends) {
            if let Some((_, drained)) = &mut self.drain {
                *drained += data.len() as u64;
                return;
            }
            if !data.is_empty() {
                self.opened = None;
            }
            match self.framer.feed(data, Instant::now()) {
                Ok(out) => {
                    if !out.is_empty() && up.write_all(&out).is_err() {
                        self.start_drain();
                    }
                }
                Err(why) if why == crate::framer::TOO_LONG => {
                    self.cut(answer(413, "too_big", &format!("at most {} bytes", crate::MAX_ANNOUNCED_BODY)), up, ends)
                }
                Err(why) => self.cut(answer(400, "bad_request", why), up, ends),
            }
        }

        /// The hub's side closed, `word` said after its last answer.
        fn cut(&mut self, word: Vec<u8>, up: &TcpStream, ends: &Ends) {
            if let Ok(mut w) = ends.word.lock() {
                *w = Some(word);
            }
            let _ = up.shutdown(Shutdown::Both);
            self.start_drain();
        }
    }

    /// The front's own answer, as the hub's look, ending the connection.
    fn answer(status: u16, code: &str, message: &str) -> Vec<u8> {
        let reason = match status {
            400 => "Bad Request",
            408 => "Request Timeout",
            413 => "Payload Too Large",
            _ => "Error",
        };
        let body = serde_json::json!({ "error": code, "message": message }).to_string();
        format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nX-Protocol: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// One plain connection: both ways until either side closes or it's
    /// idle for `idle`. (A device that half-closes its own side before
    /// the answer loses it: none of ours does.)
    fn serve_plain(mut tcp: TcpStream, upstream: SocketAddr, rules: Rules) {
        let Ok(mut up) = TcpStream::connect_timeout(&upstream, Duration::from_secs(3)) else { return };
        if tcp.set_write_timeout(Some(Duration::from_secs(60))).is_err() {
            return;
        }
        let (Ok(mut up_read), Ok(mut tcp_write), Ok(tcp_end)) = (up.try_clone(), tcp.try_clone(), tcp.try_clone()) else { return };
        let ends = Ends::default();
        // The hub to the device; then the front's own last word, if it has
        // one, and a half close: the device hears the end after the answer.
        let back = {
            let ends = ends.clone();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut up_read, &mut tcp_write);
                ends.hub_closed.store(true, Ordering::SeqCst);
                if let Some(word) = ends.last_word() {
                    let _ = tcp_write.write_all(&word);
                }
                let _ = tcp_end.shutdown(Shutdown::Write);
            })
        };
        // The device to the hub, through the gate.
        let mut gate = Gate::new(rules, tcp.peer_addr().ok().map(|a| a.ip()));
        let mut buf = vec![0u8; 64 * 1024];
        while let Some(n) = gate.read(&mut tcp, &mut buf, &mut up, &ends) {
            gate.forward(&buf[..n], &mut up, &ends);
        }
        let _ = up.shutdown(Shutdown::Both);
        let _ = back.join();
        let _ = tcp.shutdown(Shutdown::Both);
    }

    /// The plaintext waiting in `c`, onto `out`.
    fn drain(c: &mut rustls::ServerConnection, out: &mut Vec<u8>) {
        let mut chunk = [0u8; 16 * 1024];
        while let Ok(k @ 1..) = c.reader().read(&mut chunk) {
            out.extend_from_slice(&chunk[..k]);
        }
    }

    fn flush(c: &mut rustls::ServerConnection, tcp: &mut TcpStream) -> std::io::Result<()> {
        while c.wants_write() {
            c.write_tls(tcp)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tls_tests.rs"]
mod tests;

#[cfg(all(test, feature = "server"))]
#[path = "front_tests.rs"]
mod front_tests;
