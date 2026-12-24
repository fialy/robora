use super::*;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

/// A certificate for `key` with other names, an IP and dates long past.
fn odd_certificate(key: &rcgen::KeyPair) -> Vec<u8> {
    let mut p = rcgen::CertificateParams::new(vec!["somewhere-else.example".into(), "10.9.9.9".into()]).unwrap();
    p.not_before = rcgen::date_time_ymd(1999, 1, 1);
    p.not_after = rcgen::date_time_ymd(2001, 1, 1);
    p.self_signed(key).unwrap().der().to_vec()
}

/// A server showing `cert` but signing its handshake with `signer`.
#[derive(Debug)]
struct Shows(Arc<CertifiedKey>);

impl ResolvesServerCert for Shows {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

fn server(cert: &[u8], signer: &rcgen::KeyPair) -> rustls::ServerConnection {
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signer.serialize_der()));
    let signing = provider().key_provider.load_private_key(key).unwrap();
    let certified = CertifiedKey::new(vec![CertificateDer::from(cert.to_vec())], signing);
    let config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Shows(Arc::new(certified))));
    rustls::ServerConnection::new(Arc::new(config)).unwrap()
}

/// A handshake in memory between a client pinned to `pin` and `server`:
/// whether it completed, and whether the client flagged another key.
fn handshake(pin: Pin, mut server: rustls::ServerConnection) -> (Result<(), String>, bool) {
    let (config, refused) = pinned_config(pin);
    let name = ServerName::try_from("not-the-name.invalid").unwrap();
    let mut client = rustls::ClientConnection::new(config, name).unwrap();
    for _ in 0..20 {
        if !client.is_handshaking() && !server.is_handshaking() {
            return (Ok(()), refused.load(Ordering::SeqCst));
        }
        let mut wire = Vec::new();
        client.write_tls(&mut wire).unwrap();
        server.read_tls(&mut wire.as_slice()).unwrap();
        if let Err(e) = server.process_new_packets() {
            return (Err(format!("server: {e}")), refused.load(Ordering::SeqCst));
        }
        let mut wire = Vec::new();
        server.write_tls(&mut wire).unwrap();
        client.read_tls(&mut wire.as_slice()).unwrap();
        if let Err(e) = client.process_new_packets() {
            return (Err(format!("client: {e}")), refused.load(Ordering::SeqCst));
        }
    }
    (Err("never finished".into()), refused.load(Ordering::SeqCst))
}

#[test]
fn the_pinned_key_passes_whatever_the_names_and_dates() {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = odd_certificate(&key);
    let pin = Pin::of_certificate(&cert).unwrap();
    assert_eq!(pin, Pin::of_spki(&key.public_key_der()), "the pin is the key's SubjectPublicKeyInfo");
    let (r, refused) = handshake(pin, server(&cert, &key));
    assert_eq!(r, Ok(()));
    assert!(!refused);
}

#[test]
fn another_key_fails_and_is_flagged() {
    let key = rcgen::KeyPair::generate().unwrap();
    let other = rcgen::KeyPair::generate().unwrap();
    let pin = Pin::of_spki(&key.public_key_der());
    let cert = odd_certificate(&other);
    let (r, refused) = handshake(pin, server(&cert, &other));
    assert!(r.unwrap_err().starts_with("client:"));
    assert!(refused, "flagged: the caller says the identity changed");
}

#[test]
fn the_right_certificate_without_its_key_fails() {
    // Someone who copied the Mac's certificate (it's public) but hasn't
    // its key: the handshake's signature gives them away.
    let key = rcgen::KeyPair::generate().unwrap();
    let thief = rcgen::KeyPair::generate().unwrap();
    let cert = odd_certificate(&key);
    let pin = Pin::of_certificate(&cert).unwrap();
    let (r, _) = handshake(pin, server(&cert, &thief));
    let e = r.unwrap_err();
    assert!(e.starts_with("client:"), "{e}");
}

#[test]
fn a_pin_reads_back_only_from_its_own_spelling() {
    let pin = Pin([7; 32]);
    let text = pin.to_text();
    assert_eq!(text.len(), 43);
    assert_eq!(Pin::from_text(&text), Some(pin));
    for bad in ["", &text[..42], &format!("{text}A"), &format!("{}=", &text[..42]), &format!("+{}", &text[1..]), &format!("{} ", &text[..42])] {
        assert_eq!(Pin::from_text(bad), None, "{bad:?}");
    }
    // The same bytes with the last character's spare bits set.
    let last = text.as_bytes()[42];
    let twin = format!("{}{}", &text[..42], (last + 1) as char);
    assert_eq!(Pin::from_text(&twin), None, "{twin}");
    assert_eq!(Pin([0x3f, 0x2a, 0x91, 0xc0, 0x7b, 0x44, 0xe1, 0xd8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).short(), "3f2a 91c0 7b44 e1d8");
}

/// The Keychain's part, in memory: what it holds, and whether it fails.
#[cfg(feature = "server")]
#[derive(Default)]
struct Kept {
    der: std::sync::Mutex<Option<Vec<u8>>>,
    fails: bool,
    puts: std::sync::atomic::AtomicUsize,
}

#[cfg(feature = "server")]
impl KeyStore for Kept {
    fn get(&self) -> std::io::Result<Option<Vec<u8>>> {
        if self.fails {
            return Err(std::io::Error::other("the Keychain said no"));
        }
        Ok(self.der.lock().unwrap().clone())
    }
    fn put(&self, der: &[u8]) -> std::io::Result<()> {
        self.puts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut d = self.der.lock().unwrap();
        if d.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        *d = Some(der.to_vec());
        Ok(())
    }
}

/// hub-tls step 4: the key made once in the store, then the same key (the
/// same pin) at every start.
#[cfg(feature = "server")]
#[test]
fn a_key_in_a_store_is_made_once_and_kept() {
    let store = Kept::default();
    let first = HubKey::load_or_create_in(&store).unwrap().pin();
    let again = HubKey::load_or_create_in(&store).unwrap().pin();
    assert_eq!(first, again, "the same identity");
    assert_eq!(store.puts.load(std::sync::atomic::Ordering::SeqCst), 1, "made once");
}

/// A store that can't answer (a refused Keychain prompt) or holds no key
/// is an error, and no new key is put: that would change the Mac's
/// identity for every paired device.
#[cfg(feature = "server")]
#[test]
fn a_store_that_fails_or_holds_no_key_never_gets_a_new_one() {
    let refused = Kept { fails: true, ..Kept::default() };
    assert!(HubKey::load_or_create_in(&refused).is_err());
    assert_eq!(refused.puts.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing put");
    let garbage = Kept { der: std::sync::Mutex::new(Some(b"not a key".to_vec())), ..Kept::default() };
    let e = HubKey::load_or_create_in(&garbage).err().expect("not a key");
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(garbage.puts.load(std::sync::atomic::Ordering::SeqCst), 0, "left as it is");
    assert_eq!(garbage.der.lock().unwrap().as_deref(), Some(&b"not a key"[..]));
}

/// Two starts at once: the one that puts second takes the other's key.
#[cfg(feature = "server")]
#[test]
fn a_key_put_meanwhile_is_the_one_taken() {
    struct Raced(Kept, rcgen::KeyPair);
    impl KeyStore for Raced {
        fn get(&self) -> std::io::Result<Option<Vec<u8>>> {
            self.0.get()
        }
        fn put(&self, der: &[u8]) -> std::io::Result<()> {
            // Another start put its key first.
            let _ = self.0.put(&self.1.serialize_der());
            self.0.put(der)
        }
    }
    let theirs = rcgen::KeyPair::generate().unwrap();
    let want = Pin::of_spki(&theirs.public_key_der());
    let store = Raced(Kept::default(), theirs);
    assert_eq!(HubKey::load_or_create_in(&store).unwrap().pin(), want);
}

/// The key is had before any port is bound, and its errors say they're
/// the key's: a caller that starts again without TLS gets the same port,
/// and can tell the owner it was the key.
#[cfg(feature = "server")]
#[test]
fn a_hub_whose_key_fails_binds_nothing_and_says_it_was_the_key() {
    use learning_skills_store::log;
    let dir = std::env::temp_dir().join(format!("lsa-key-first-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.db");
    let conn = learning_skills_store::open_at(&path).unwrap();
    log::enable_sync(&conn, None).unwrap();
    let library = log::library_id(&conn);
    // Below the range port 0 is given from: no other test's listener can
    // take it between here and the second start (a freed port from that
    // range could be, and the hub then fell back to another).
    let port = crate::test_ports::refused_port();
    let options = |tls| {
        let mut o = crate::Options::new(path.clone(), "Test Mac", "hub-key-first", &library);
        o.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        o.advertise = false;
        o.port = port;
        o.tls = tls;
        o
    };
    let refused = Arc::new(Kept { fails: true, ..Kept::default() });
    let e = crate::HubServer::start(options(Some(TlsOptions::in_store(refused)))).err().expect("no key, no hub");
    assert!(is_key_error(&e), "{e}");
    let again = crate::HubServer::start(options(None)).unwrap();
    assert_eq!(again.port, port, "the HTTP port was never taken");
    again.stop();
    let other = std::io::Error::other("not the key");
    assert!(!is_key_error(&other));
    let _ = std::fs::remove_dir_all(&dir);
}
