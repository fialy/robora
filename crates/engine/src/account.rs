//! Signing in to an account on the server (design §9 step 4, the engine
//! half): email codes, the account's devices, signing out. The apps keep
//! the token in the Keychain through `TokenStore`; it never goes into the
//! library's database.
//!
//! What the store keeps is one small JSON value (`Saved`), so signing out
//! drops the token but remembers which account this library belongs to:
//! signing in again to that account picks up its pending changes, and
//! another account's library is refused.
//!
//! Every call to the server is made with the engine's lock released.

use crate::{Engine, EngineError, guard};
pub use learning_skills_net::account::DeviceInfo;
use learning_skills_net::account::{AccountApi, HttpAccount, Verify};
use learning_skills_store::{assets, log};
use learning_skills_sync::TransportError;
use serde_json::{Value, json};

/// Where the app keeps the account's token: the Keychain on the Mac and
/// the iPhone. One value, set and read whole.
pub trait TokenStore: Send + Sync {
    fn get(&self) -> Option<String>;
    fn set(&self, value: &str) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

/// The account this library syncs with, as kept in the `TokenStore`.
#[derive(Clone, PartialEq)]
pub struct Saved {
    pub server: String,
    pub user_id: String,
    pub library_id: String,
    /// `None` once signed out.
    pub token: Option<String>,
}

/// Never the token: only whether there is one.
impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved")
            .field("server", &self.server)
            .field("user_id", &self.user_id)
            .field("library_id", &self.library_id)
            .field("signed_in", &self.token.is_some())
            .finish()
    }
}

const SAVED_VERSION: u64 = 1;

/// A wrong or expired sign-in code: a whole sentence, said as it is, as
/// pairing's is (`WRONG_CODE`).
const SIGN_IN_WRONG_CODE: &str = "That code is wrong or has expired. Ask for a new one.";

impl Saved {
    fn to_json(&self) -> String {
        json!({ "v": SAVED_VERSION, "server": self.server, "user_id": self.user_id, "library_id": self.library_id, "token": self.token }).to_string()
    }

    fn from_json(s: &str) -> Option<Saved> {
        let v: Value = serde_json::from_str(s).ok()?;
        if v.get("v").and_then(Value::as_u64) != Some(SAVED_VERSION) {
            return None;
        }
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Some(Saved { server: text("server")?, user_id: text("user_id")?, library_id: text("library_id")?, token: text("token").filter(|t| !t.is_empty()) })
    }
}

/// What the store holds, if it's ours and readable.
pub fn saved(tokens: &dyn TokenStore) -> Option<Saved> {
    tokens.get().as_deref().and_then(Saved::from_json)
}

#[derive(Clone, Debug, PartialEq)]
pub struct SignInResult {
    pub user_id: String,
    pub library_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SignOutResult {
    /// Kept here, to go after the next sign-in to the same account.
    pub unsent_changes: u32,
    pub unsent_pictures: u32,
    /// `false`: the server couldn't be reached, so this device is still in
    /// the account's list until it's removed there (the token is gone here
    /// either way).
    pub server_told: bool,
}

fn keychain(e: String) -> EngineError {
    EngineError::Other { message: format!("couldn't keep the sign-in: {e}") }
}

impl Engine {
    /// Email a sign-in code to `email`.
    pub fn sign_in_start(&self, server: String, email: String) -> Result<(), EngineError> {
        crate::capped("server's address", &server, crate::caps::ADDRESS)?;
        self.sign_in_start_via(&HttpAccount::new(&server), email)
    }

    pub fn sign_in_start_via(&self, api: &dyn AccountApi, email: String) -> Result<(), EngineError> {
        crate::capped("email", &email, crate::caps::EMAIL)?;
        guard(|| Ok(api.start(&email)?))
    }

    /// The code from the email signs this device in: the token goes into
    /// `tokens`, and this library syncs with the account's from now on
    /// (the notes already here go up with the next sync). A library that
    /// syncs with a Mac, or with another account, is refused.
    /// `platform`: `mac`, `iphone`, `ipad` or `nvim`.
    pub fn sign_in_verify(&self, server: String, email: String, code: String, platform: String, tokens: &dyn TokenStore) -> Result<SignInResult, EngineError> {
        crate::capped("server's address", &server, crate::caps::ADDRESS)?;
        self.sign_in_verify_via(&HttpAccount::new(&server), server, email, code, platform, tokens)
    }

    pub fn sign_in_verify_via(&self, api: &dyn AccountApi, server: String, email: String, code: String, platform: String, tokens: &dyn TokenStore) -> Result<SignInResult, EngineError> {
        crate::capped("email", &email, crate::caps::EMAIL)?;
        crate::capped("code", &code, crate::caps::CODE)?;
        crate::capped("platform", &platform, crate::caps::PLATFORM)?;
        let before = saved(tokens);
        let (enabled, library_id, device_id, device_name) =
            self.with(|s| Ok((log::enabled(&s.conn), log::library_id(&s.conn), log::device_id(&s.conn), log::device_name(&s.conn))))?;
        if device_id.is_empty() {
            return Err(EngineError::Other { message: "this library has no device id".into() });
        }
        // Syncing already, but not with an account: with the Mac. Moving it
        // to an account is design step 5.
        if enabled && before.as_ref().is_none_or(|a| a.library_id != library_id) {
            return Err(EngineError::Other { message: "this library syncs with your Mac; moving it to an account isn't possible yet".into() });
        }
        let v = Verify { email: &email, code: &code, device_id: &device_id, device_name: &device_name, platform: &platform };
        let signed = guard(|| {
            api.verify(&v).map_err(|e| match e {
                TransportError::Unauthorized => EngineError::Other { message: SIGN_IN_WRONG_CODE.into() },
                e => e.into(),
            })
        })?;
        if enabled && signed.library_id != library_id {
            // Signed in on the server, but this library is another
            // account's: undo that, so the device isn't left in its list.
            let _ = api.remove_device(&signed.device_token, &device_id);
            return Err(EngineError::Other { message: "this device's notes belong to another account; sign in to that one".into() });
        }
        let now = Saved { server, user_id: signed.user_id.clone(), library_id: signed.library_id.clone(), token: Some(signed.device_token.clone()) };
        // The token first: if turning sync on then fails, signing in again
        // still finds this library's account.
        if let Err(e) = tokens.set(&now.to_json()) {
            let _ = api.remove_device(&signed.device_token, &device_id);
            return Err(keychain(e));
        }
        if !enabled {
            self.with(|s| Ok(log::enable_sync(&s.conn, Some(&signed.library_id))?))?;
        }
        Ok(SignInResult { user_id: signed.user_id, library_id: signed.library_id })
    }

    /// The account's signed-in devices.
    pub fn devices(&self, server: String, tokens: &dyn TokenStore) -> Result<Vec<DeviceInfo>, EngineError> {
        crate::capped("server's address", &server, crate::caps::ADDRESS)?;
        self.devices_via(&HttpAccount::new(&server), tokens)
    }

    pub fn devices_via(&self, api: &dyn AccountApi, tokens: &dyn TokenStore) -> Result<Vec<DeviceInfo>, EngineError> {
        let token = saved(tokens).and_then(|a| a.token).ok_or(EngineError::Unauthorized)?;
        guard(|| Ok(api.devices(&token)?))
    }

    /// Sign this device out: removed from the account on the server, and
    /// its token dropped here. Nothing waiting is dropped; the counts say
    /// what stays, for the app's warning.
    pub fn sign_out(&self, server: String, tokens: &dyn TokenStore) -> Result<SignOutResult, EngineError> {
        crate::capped("server's address", &server, crate::caps::ADDRESS)?;
        self.sign_out_via(&HttpAccount::new(&server), tokens)
    }

    pub fn sign_out_via(&self, api: &dyn AccountApi, tokens: &dyn TokenStore) -> Result<SignOutResult, EngineError> {
        let (unsent_changes, unsent_pictures, device_id) = self.with(|s| {
            let changes = log::pending(&s.conn)?.iter().filter(|(_, _, pushed)| !pushed).count();
            let (_, pictures) = assets::status(&s.conn)?;
            Ok((changes as u32, pictures, log::device_id(&s.conn)))
        })?;
        let Some(mut a) = saved(tokens) else {
            return Ok(SignOutResult { unsent_changes, unsent_pictures, server_told: false });
        };
        let Some(token) = a.token.take() else {
            return Ok(SignOutResult { unsent_changes, unsent_pictures, server_told: false });
        };
        let server_told = match guard(|| Ok(api.remove_device(&token, &device_id)?)) {
            Ok(()) => true,
            // Already out on the server.
            Err(EngineError::Unauthorized) => true,
            Err(_) => false,
        };
        tokens.set(&a.to_json()).map_err(keychain)?;
        Ok(SignOutResult { unsent_changes, unsent_pictures, server_told })
    }
}

#[cfg(test)]
mod debug_tests {
    /// The saved account holds the device's token: its debug form never
    /// prints it.
    #[test]
    fn a_saved_account_never_prints_its_token() {
        let s = super::Saved { server: "https://sync.example.org".into(), user_id: "u1".into(), library_id: "l1".into(), token: Some("SECRET-device-token".into()) };
        let shown = format!("{s:?}");
        assert!(!shown.contains("SECRET-device-token"), "{shown}");
        assert!(shown.contains("u1") && shown.contains("signed_in: true"), "{shown}");
    }
}
