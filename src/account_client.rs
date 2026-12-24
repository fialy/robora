//! Signing in on the Mac, for packs (`docs/design/packs-in-the-apps.md`
//! §4): an email code, through `HttpAccount`; the token in the Keychain
//! (`keychain`), never in `library.db`, the settings or a log.
//!
//! No GPUI here, and every call blocks: the screens run these off the
//! main thread (`packs_ui`), with nothing borrowed.

use learning_skills_engine::account::TokenStore;
use learning_skills_net::account::{AccountApi, Verify};
use learning_skills_sync::TransportError;
use serde_json::{Value, json};

/// The server, once the domain exists (`https://api.<domain>`). Until
/// then, packs aren't online and the rest of the app works as before.
pub const SERVER: Option<&str> = None;

/// The server to use: `LSKILLS_SERVER` when set (a local test, the
/// rehearsal), otherwise `SERVER`.
pub fn server() -> Option<String> {
    server_for(std::env::var("LSKILLS_SERVER").ok().as_deref())
}

/// The server for `LSKILLS_SERVER` = `named`. A throwaway run uses only a
/// named one, never the real server.
pub fn server_for(named: Option<&str>) -> Option<String> {
    let named = named.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if crate::sandbox::on() {
        return named;
    }
    named.or_else(|| SERVER.map(str::to_string))
}

/// Who's signed in, as every window shows it. Its debug form shows the
/// address's domain only.
#[derive(Clone, Default, PartialEq)]
pub enum AccountState {
    /// Not read yet.
    #[default]
    Unknown,
    /// No server in this build.
    NotOnline,
    SignedOut,
    SignedIn { email: String },
}

impl std::fmt::Debug for AccountState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccountState::Unknown => f.write_str("Unknown"),
            AccountState::NotOnline => f.write_str("NotOnline"),
            AccountState::SignedOut => f.write_str("SignedOut"),
            AccountState::SignedIn { email } => f.debug_struct("SignedIn").field("email", &EmailDomain(email)).finish(),
        }
    }
}

/// An address in a debug form: `…@domain`, never the name before it
/// (an address is personal).
struct EmailDomain<'a>(&'a str);

impl std::fmt::Debug for EmailDomain<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.rsplit_once('@') {
            Some((_, domain)) => write!(f, "{:?}", format!("…@{domain}")),
            None => f.write_str("\"…\""),
        }
    }
}

impl AccountState {
    /// The account chip's second line.
    pub fn plan_line(&self) -> &'static str {
        match self {
            AccountState::SignedIn { .. } => "Signed in",
            _ => crate::account::LOCAL_PLAN,
        }
    }

    /// The account menu's first line.
    pub fn menu_header(&self) -> String {
        match self {
            AccountState::SignedIn { email } => email.clone(),
            _ => "Not signed in".into(),
        }
    }
}

/// What the Keychain item holds, as one JSON value.
#[derive(Clone, PartialEq)]
pub struct Saved {
    pub server: String,
    pub email: String,
    /// This Mac's id on the server: random, kept across sign-ins.
    pub device_id: String,
    pub token: String,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The address's domain only (as net's `Verify` and
        // `ProviderSignedIn` show it), never the name before it.
        let email = match self.email.rsplit_once('@') {
            Some((_, domain)) => format!("{:?}", format!("…@{domain}")),
            None => format!("{:?}", "…"),
        };
        write!(f, "Saved {{ server: {:?}, email: {email}, device_id: {:?}, token: … }}", self.server, self.device_id)
    }
}

const SAVED_VERSION: u64 = 1;

impl Saved {
    fn to_json(&self) -> String {
        json!({ "v": SAVED_VERSION, "server": self.server, "email": self.email, "device_id": self.device_id, "token": self.token }).to_string()
    }

    fn from_json(s: &str) -> Option<Saved> {
        let v: Value = serde_json::from_str(s).ok()?;
        if v.get("v").and_then(Value::as_u64) != Some(SAVED_VERSION) {
            return None;
        }
        let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        Some(Saved { server: text("server")?, email: text("email")?, device_id: text("device_id")?, token: text("token")? })
    }
}

/// What the store holds, if it's ours and readable.
pub fn saved(tokens: &dyn TokenStore) -> Option<Saved> {
    tokens.get().as_deref().and_then(Saved::from_json)
}

/// Who's signed in to `server` (none: packs aren't online).
pub fn load(tokens: &dyn TokenStore, server: Option<&str>) -> AccountState {
    let Some(server) = server else { return AccountState::NotOnline };
    match saved(tokens) {
        Some(s) if s.server == server => AccountState::SignedIn { email: s.email },
        _ => AccountState::SignedOut,
    }
}

/// The token for `server`, for a call that needs one. Don't keep it.
/// (Find packs and Publish use it, from step 2.)
#[cfg_attr(not(test), allow(dead_code))]
pub fn token(tokens: &dyn TokenStore, server: &str) -> Option<String> {
    saved(tokens).filter(|s| s.server == server).map(|s| s.token)
}

/// An email address as typed: trimmed and lower case, or why it isn't one.
pub fn check_email(raw: &str) -> Result<String, String> {
    let e = raw.trim().to_lowercase();
    let no = || Err("That doesn't look like an email address.".to_string());
    if e.is_empty() || e.len() > 254 || e.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return no();
    }
    let Some((local, domain)) = e.split_once('@') else { return no() };
    if local.is_empty() || domain.contains('@') || !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') {
        return no();
    }
    Ok(e)
}

/// The code from the email: 8 digits, spaces allowed between them.
pub fn check_code(raw: &str) -> Result<String, String> {
    let c: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if c.len() == 8 && c.bytes().all(|b| b.is_ascii_digit()) { Ok(c) } else { Err("The code is the 8 digits in the email.".into()) }
}

/// What the sheet says for an error from the server.
pub fn message(e: &TransportError) -> String {
    match e {
        TransportError::Offline => "Can't reach the server. Your notes are fine; try again when you're online.".into(),
        TransportError::Unauthorized => "That code isn't right, or it's more than 10 minutes old. Send a new one.".into(),
        TransportError::RetryLater(_) => "Too many tries for now. Wait a minute, then try again.".into(),
        TransportError::Permanent(m) => m.chars().take(300).collect(),
        _ => "Something went wrong on the server. Your notes are fine; try again later.".into(),
    }
}

/// Email a code to `email`.
pub fn start(api: &dyn AccountApi, email: &str) -> Result<(), String> {
    let email = check_email(email)?;
    api.start(&email).map_err(|e| message(&e))
}

/// Sign in to `server` with the code: the token goes into `tokens`.
pub fn verify(api: &dyn AccountApi, tokens: &dyn TokenStore, server: &str, email: &str, code: &str) -> Result<AccountState, String> {
    let email = check_email(email)?;
    let code = check_code(code)?;
    let device_id = saved(tokens).filter(|s| s.server == server).map(|s| s.device_id).unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let got = api
        .verify(&Verify { email: &email, code: &code, device_id: &device_id, device_name: "Mac", platform: "mac" })
        .map_err(|e| message(&e))?;
    let s = Saved { server: server.to_string(), email: email.clone(), device_id, token: got.device_token };
    tokens.set(&s.to_json()).map_err(|_| "This Mac's Keychain didn't take the sign-in. Try again.".to_string())?;
    Ok(AccountState::SignedIn { email })
}

/// Sign in to `server` with the code Google's window came back with, and
/// `req`'s verifier and nonce: the token goes into `tokens`.
pub fn google(api: &dyn AccountApi, tokens: &dyn TokenStore, server: &str, code: &str, req: &learning_skills_net::oauth::Request) -> Result<AccountState, String> {
    let device_id = saved(tokens).filter(|s| s.server == server).map(|s| s.device_id).unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let g = learning_skills_net::account::GoogleSignIn { code, code_verifier: &req.verifier, nonce: &req.nonce, device_id: &device_id, device_name: "Mac", platform: "mac" };
    let got = api.google(&g).map_err(|e| match e {
        TransportError::Unauthorized => "Google didn\u{2019}t confirm that sign-in. Try again, or use your email.".to_string(),
        e => message(&e),
    })?;
    // No address from Google: the menu still says who.
    let email = got.email.unwrap_or_else(|| "Google account".into());
    let s = Saved { server: server.to_string(), email: email.clone(), device_id, token: got.signed.device_token };
    tokens.set(&s.to_json()).map_err(|_| "This Mac's Keychain didn't take the sign-in. Try again.".to_string())?;
    Ok(AccountState::SignedIn { email })
}

/// Sign this Mac out: the server is told if it can be, and the token is
/// forgotten here whatever it says.
pub fn sign_out(api: &dyn AccountApi, tokens: &dyn TokenStore) -> AccountState {
    if let Some(s) = saved(tokens) {
        let _ = api.remove_device(&s.token, &s.device_id);
    }
    let _ = tokens.clear();
    AccountState::SignedOut
}

/// A store in memory: tests, and never the Keychain.
#[cfg(any(test, not(target_os = "macos")))]
#[derive(Default)]
pub struct MemoryTokens(std::sync::Mutex<Option<String>>);

#[cfg(any(test, not(target_os = "macos")))]
impl TokenStore for MemoryTokens {
    fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    fn set(&self, value: &str) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(value.to_string());
        Ok(())
    }
    fn clear(&self) -> Result<(), String> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

#[cfg(test)]
#[path = "account_client_tests.rs"]
mod tests;
