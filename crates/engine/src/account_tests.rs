//! Signing in to an account (design §9 step 4, the engine half), with a
//! fake server and a token store in memory.

use super::*;
use crate::account::{SignInResult, SignOutResult, TokenStore};
use learning_skills_net::account::{AccountApi, DeviceInfo, SignedIn, Verify};
use std::sync::Arc;

const SERVER: &str = "https://sync.example.org";
const CODE: &str = "12345678";

fn temp_db(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("lsa-engine-acct-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("library.db").to_string_lossy().into_owned()
}

fn engine(name: &str) -> Arc<Engine> {
    Arc::new(Engine::open(temp_db(name), "Test phone".into()).unwrap())
}

/// A server for the tests: one account, whose library is `library_id`.
/// It notes every call, and whether the engine's lock was free then.
struct Fake {
    engine: Arc<Engine>,
    library_id: Mutex<String>,
    calls: Mutex<Vec<String>>,
    lock_free: Mutex<Vec<bool>>,
    /// The next sign-out answers this.
    remove_fails: Mutex<Option<TransportError>>,
    token: Mutex<u32>,
}

impl Fake {
    fn new(engine: &Arc<Engine>, library_id: &str) -> Fake {
        Fake {
            engine: engine.clone(),
            library_id: Mutex::new(library_id.into()),
            calls: Mutex::default(),
            lock_free: Mutex::default(),
            remove_fails: Mutex::default(),
            token: Mutex::new(0),
        }
    }

    fn note(&self, call: String) {
        self.lock_free.lock().unwrap().push(self.engine.state.try_lock().is_ok());
        self.calls.lock().unwrap().push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn current_token(&self) -> String {
        format!("tok-{}", self.token.lock().unwrap())
    }
}

impl AccountApi for Fake {
    fn start(&self, email: &str) -> Result<(), TransportError> {
        self.note(format!("start {email}"));
        Ok(())
    }

    fn verify(&self, v: &Verify) -> Result<SignedIn, TransportError> {
        self.note(format!("verify {} {} {} {}", v.email, v.device_id, v.device_name, v.platform));
        if v.code != CODE {
            return Err(TransportError::Unauthorized);
        }
        *self.token.lock().unwrap() += 1;
        Ok(SignedIn { device_token: self.current_token(), user_id: "user-1".into(), library_id: self.library_id.lock().unwrap().clone(), server_id: "server-1".into() })
    }

    fn devices(&self, token: &str) -> Result<Vec<DeviceInfo>, TransportError> {
        self.note(format!("devices {token}"));
        if token != self.current_token() {
            return Err(TransportError::SignedOut);
        }
        Ok(vec![DeviceInfo { device_id: "d".into(), name: "Test phone".into(), platform: "iphone".into(), signed_in_at: 1, last_seen: 2, this: true }])
    }

    fn remove_device(&self, token: &str, device_id: &str) -> Result<(), TransportError> {
        self.note(format!("remove {token} {device_id}"));
        match self.remove_fails.lock().unwrap().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// The Keychain, in memory.
#[derive(Default)]
struct Tokens {
    value: Mutex<Option<String>>,
}

impl TokenStore for Tokens {
    fn get(&self) -> Option<String> {
        self.value.lock().unwrap().clone()
    }
    fn set(&self, value: &str) -> Result<(), String> {
        *self.value.lock().unwrap() = Some(value.into());
        Ok(())
    }
    fn clear(&self) -> Result<(), String> {
        *self.value.lock().unwrap() = None;
        Ok(())
    }
}

/// The token kept, if any.
fn token(t: &Tokens) -> Option<String> {
    account::saved(t).and_then(|a| a.token)
}

fn unpushed(e: &Engine) -> usize {
    e.with(|s| Ok(log::pending(&s.conn)?.iter().filter(|(_, _, pushed)| !pushed).count())).unwrap()
}

fn sign_in(e: &Engine, api: &Fake, tokens: &Tokens) -> Result<SignInResult, EngineError> {
    e.sign_in_start_via(api, "me@example.org".into())?;
    e.sign_in_verify_via(api, SERVER.into(), "me@example.org".into(), CODE.into(), "iphone".into(), tokens)
}

#[test]
fn signing_in_keeps_the_token_and_syncs_the_library_with_the_account() {
    let e = engine("sign-in");
    let mine = e.create_note(None, "Written before signing in".into()).unwrap();
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    assert!(!e.is_paired().unwrap());

    let r = sign_in(&e, &api, &tokens).unwrap();
    assert_eq!(r, SignInResult { user_id: "user-1".into(), library_id: "account-lib".into() });
    assert_eq!(token(&tokens).as_deref(), Some("tok-1"));
    let saved = account::saved(&tokens).unwrap();
    assert_eq!((saved.server.as_str(), saved.user_id.as_str(), saved.library_id.as_str()), (SERVER, "user-1", "account-lib"));
    // Sync is on, with the account's library, and the notes already here
    // are waiting to go up to it.
    assert!(e.is_paired().unwrap());
    let (lib, device_id) = e.with(|s| Ok((log::library_id(&s.conn), log::device_id(&s.conn)))).unwrap();
    assert_eq!(lib, "account-lib");
    assert!(unpushed(&e) > 0);
    assert!(e.note(mine).is_ok());
    // The server heard this device's id, name and platform.
    assert_eq!(api.calls(), ["start me@example.org".to_string(), format!("verify me@example.org {device_id} Test phone iphone")]);
    // The token never went into the library's database.
    let db = e.with(|s| Ok(s.db_path.clone())).unwrap();
    let bytes = std::fs::read(&db).unwrap();
    assert!(!bytes.windows(5).any(|w| w == b"tok-1"));
}

#[test]
fn a_wrong_code_changes_nothing() {
    let e = engine("wrong-code");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    let err = e.sign_in_verify_via(&api, SERVER.into(), "me@example.org".into(), "00000000".into(), "iphone".into(), &tokens).unwrap_err();
    // A whole sentence, said as it is, as pairing's is (`WRONG_CODE`).
    assert!(matches!(&err, EngineError::Other { message } if message == "That code is wrong or has expired. Ask for a new one."), "{err:?}");
    assert_eq!(tokens.get(), None);
    assert!(!e.is_paired().unwrap());
}

#[test]
fn a_library_paired_with_a_mac_is_refused_before_anything_is_sent() {
    let e = engine("paired");
    e.with(|s| Ok(log::enable_sync(&s.conn, Some("macs-lib"))?)).unwrap();
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    let err = e.sign_in_verify_via(&api, SERVER.into(), "me@example.org".into(), CODE.into(), "iphone".into(), &tokens).unwrap_err();
    assert!(matches!(&err, EngineError::Other { message } if message.contains("Mac")), "{err:?}");
    assert!(api.calls().is_empty(), "no code was used up");
    assert_eq!(tokens.get(), None);
    assert_eq!(e.with(|s| Ok(log::library_id(&s.conn))).unwrap(), "macs-lib");
}

#[test]
fn signing_out_keeps_whats_waiting_and_says_how_much() {
    let e = engine("sign-out");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    sign_in(&e, &api, &tokens).unwrap();
    e.create_note(None, "Not synced yet".into()).unwrap();
    let waiting = unpushed(&e);
    assert!(waiting > 0);

    let r = e.sign_out_via(&api, &tokens).unwrap();
    assert_eq!(r, SignOutResult { unsent_changes: waiting as u32, unsent_pictures: 0, server_told: true });
    assert_eq!(token(&tokens), None, "the token is gone");
    assert_eq!(unpushed(&e), waiting, "nothing waiting was dropped");
    assert!(e.is_paired().unwrap(), "changes are still recorded, to go after the next sign-in");
    let device_id = e.with(|s| Ok(log::device_id(&s.conn))).unwrap();
    assert_eq!(api.calls().last().unwrap(), &format!("remove tok-1 {device_id}"));

    // Signing in again to the same account picks up where it was.
    let r = sign_in(&e, &api, &tokens).unwrap();
    assert_eq!(r.library_id, "account-lib");
    assert_eq!(token(&tokens).as_deref(), Some("tok-2"));
    assert_eq!(unpushed(&e), waiting);
}

#[test]
fn signing_out_offline_drops_the_token_here_and_says_the_server_wasnt_told() {
    for failure in [TransportError::Offline, TransportError::RetryLater(None)] {
        let e = engine("sign-out-offline");
        let api = Fake::new(&e, "account-lib");
        let tokens = Tokens::default();
        sign_in(&e, &api, &tokens).unwrap();
        *api.remove_fails.lock().unwrap() = Some(failure.clone());
        let r = e.sign_out_via(&api, &tokens).unwrap();
        assert!(!r.server_told, "{failure:?}");
        assert_eq!(token(&tokens), None, "{failure:?}");
    }
    // Already signed out on the server (from another device): that's told.
    let e = engine("sign-out-gone");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    sign_in(&e, &api, &tokens).unwrap();
    *api.remove_fails.lock().unwrap() = Some(TransportError::SignedOut);
    assert!(e.sign_out_via(&api, &tokens).unwrap().server_told);
    // And signing out when not signed in sends nothing.
    let before = api.calls().len();
    let r = e.sign_out_via(&api, &tokens).unwrap();
    assert!(!r.server_told);
    assert_eq!(api.calls().len(), before);
}

#[test]
fn another_accounts_library_is_refused_and_that_sign_in_undone() {
    let e = engine("other-account");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    sign_in(&e, &api, &tokens).unwrap();
    e.sign_out_via(&api, &tokens).unwrap();
    // Now a different account, with its own library.
    *api.library_id.lock().unwrap() = "someone-elses-lib".into();
    let err = sign_in(&e, &api, &tokens).unwrap_err();
    assert!(matches!(&err, EngineError::Other { message } if message.contains("another account")), "{err:?}");
    assert_eq!(token(&tokens), None);
    assert_eq!(account::saved(&tokens).unwrap().library_id, "account-lib", "still this account's library");
    assert_eq!(e.with(|s| Ok(log::library_id(&s.conn))).unwrap(), "account-lib");
    assert!(api.calls().last().unwrap().starts_with("remove tok-2 "), "the server forgets that device");
}

#[test]
fn the_devices_are_listed_with_the_kept_token() {
    let e = engine("devices");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    assert!(matches!(e.devices_via(&api, &tokens), Err(EngineError::Unauthorized)), "not signed in");
    sign_in(&e, &api, &tokens).unwrap();
    let list = e.devices_via(&api, &tokens).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].this);
    // Signed out from another device: today's "not paired" error (the
    // Swift API's cases stay as they are).
    *api.token.lock().unwrap() += 1;
    assert!(matches!(e.devices_via(&api, &tokens), Err(EngineError::Unauthorized)));
}

#[test]
fn no_call_to_the_server_holds_the_engine() {
    let e = engine("no-lock");
    let api = Fake::new(&e, "account-lib");
    let tokens = Tokens::default();
    sign_in(&e, &api, &tokens).unwrap();
    e.devices_via(&api, &tokens).unwrap();
    e.sign_out_via(&api, &tokens).unwrap();
    let free = api.lock_free.lock().unwrap().clone();
    assert_eq!(free.len(), 4);
    assert!(free.iter().all(|&f| f), "{free:?}");
}

#[test]
fn a_store_that_cant_keep_the_token_leaves_sync_as_it_was() {
    struct Broken;
    impl TokenStore for Broken {
        fn get(&self) -> Option<String> {
            None
        }
        fn set(&self, _: &str) -> Result<(), String> {
            Err("the Keychain is locked".into())
        }
        fn clear(&self) -> Result<(), String> {
            Err("the Keychain is locked".into())
        }
    }
    let e = engine("broken-store");
    let api = Fake::new(&e, "account-lib");
    let err = e.sign_in_verify_via(&api, SERVER.into(), "me@example.org".into(), CODE.into(), "iphone".into(), &Broken).unwrap_err();
    assert!(matches!(&err, EngineError::Other { message } if message.contains("Keychain")), "{err:?}");
    assert!(!e.is_paired().unwrap(), "not tied to the account without a token to sync with");
}

#[test]
fn protocol_2s_refusals_map_onto_todays_errors() {
    assert!(matches!(EngineError::from(TransportError::SignedOut), EngineError::Unauthorized));
    assert!(matches!(EngineError::from(TransportError::OverPlan("this account is full".into())), EngineError::Other { message } if message.contains("full")));
    assert!(matches!(EngineError::from(TransportError::Moved("https://sync.example.org".into())), EngineError::Other { message } if message.contains("moved")));
}

/// The account calls' fields are capped before anything goes out.
#[test]
fn account_fields_over_their_caps_are_refused_before_anything_goes_out() {
    let e = Engine::open(temp_db("account-caps"), "Phone".into()).unwrap();
    let tokens = Tokens::default();
    let msg = |r: Result<(), EngineError>| match r {
        Err(EngineError::Other { message }) => message,
        r => panic!("{r:?}"),
    };
    let server = "http://127.0.0.1:1";
    assert_eq!(msg(e.sign_in_start(format!("http://{}", "h".repeat(2048)), "a@b.org".into())), "The server's address is too long.");
    assert_eq!(msg(e.sign_in_start(server.into(), format!("{}@b.org", "a".repeat(250)))), "The email is too long.");
    assert_eq!(msg(e.sign_in_verify(server.into(), "a@b.org".into(), "1".repeat(65), "ios".into(), &tokens).map(|_| ())), "The code is too long.");
    assert_eq!(msg(e.sign_in_verify(server.into(), "a@b.org".into(), "12345678".into(), "p".repeat(33), &tokens).map(|_| ())), "The platform is too long.");
    assert_eq!(msg(e.devices(format!("http://{}", "h".repeat(2048)), &tokens).map(|_| ())), "The server's address is too long.");
    assert_eq!(msg(e.sign_out(format!("http://{}", "h".repeat(2048)), &tokens).map(|_| ())), "The server's address is too long.");
    assert!(tokens.get().is_none());
}
