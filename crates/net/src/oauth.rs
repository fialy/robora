//! Signing in with Google from an app (`docs/design/server.md` §2.1b): the
//! address the system's web sign-in window opens, and reading the address
//! it comes back to. Plain Rust, so the Mac and the iPhone share it.
//!
//! The app never sees a secret or Google's tokens: it gets an
//! authorization code, and sends that with its PKCE verifier and the
//! nonce to the server, which trades them with Google and checks the ID
//! token (`crates/server/src/google.rs`).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const SUFFIX: &str = ".apps.googleusercontent.com";
/// The longest code taken back (the server takes the same).
const MAX_CODE: usize = 4096;

/// The apps' Google client: a native ("iOS" type) client id, and its
/// return address, the reversed id.
#[derive(Clone, Debug, PartialEq)]
pub struct GoogleClient {
    client_id: String,
    redirect_uri: String,
}

impl GoogleClient {
    /// Only a Google native client id, with its own return address.
    pub fn new(client_id: &str, redirect_uri: &str) -> Option<GoogleClient> {
        let prefix = client_id.strip_suffix(SUFFIX)?;
        if prefix.is_empty() || prefix.len() > 200 || !prefix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        (redirect_uri == format!("com.googleusercontent.apps.{prefix}:/oauth2redirect"))
            .then(|| GoogleClient { client_id: client_id.to_string(), redirect_uri: redirect_uri.to_string() })
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// What the web sign-in window watches for: the return address's scheme.
    pub fn callback_scheme(&self) -> &str {
        self.redirect_uri.split(':').next().unwrap_or_default()
    }
}

/// Which sign-ins the server offers (`GET /v1/auth/providers`).
#[derive(Clone, Debug, PartialEq)]
pub struct Providers {
    pub google: Option<GoogleClient>,
    pub apple: bool,
}

impl Providers {
    /// None: an old server, or one without them set up.
    pub fn none() -> Providers {
        Providers { google: None, apple: false }
    }

    /// The server's answer. Anything not as expected offers nothing.
    pub fn from_json(v: &Value) -> Providers {
        let google = v.get("google").and_then(|g| {
            let s = |k: &str| g.get(k).and_then(Value::as_str);
            GoogleClient::new(s("client_id")?, s("redirect_uri")?)
        });
        Providers { google, apple: v.get("apple").and_then(Value::as_bool).unwrap_or(false) }
    }
}

/// One sign-in's secrets: made fresh for each, kept until the window
/// comes back, never shown.
#[derive(Clone, PartialEq)]
pub struct Request {
    pub verifier: String,
    pub state: String,
    pub nonce: String,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Request { … }")
    }
}

/// Why the window came back without a code.
#[derive(Clone, Debug, PartialEq)]
pub enum Returned {
    /// The person closed it, or said no.
    Cancelled,
    /// Google said why (its `error`).
    Refused(String),
    /// Not an answer to this request.
    Bad,
}

fn random() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

impl Request {
    pub fn new() -> Result<Request, String> {
        Ok(Request { verifier: random()?, state: random()?, nonce: random()? })
    }

    /// PKCE's S256 challenge: what Google gets instead of the verifier.
    pub fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()))
    }

    /// The address the web sign-in window opens.
    pub fn authorize_url(&self, c: &GoogleClient) -> String {
        let mut u = url::Url::parse(AUTHORIZE).expect("Google's address");
        u.query_pairs_mut()
            .append_pair("client_id", &c.client_id)
            .append_pair("redirect_uri", &c.redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", "openid email")
            .append_pair("code_challenge", &self.challenge())
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &self.state)
            .append_pair("nonce", &self.nonce);
        u.into()
    }

    /// The code from the address the window came back to: only at `c`'s
    /// return address, and only with this request's `state`.
    pub fn code_from(&self, c: &GoogleClient, back: &str) -> Result<String, Returned> {
        let (at, query) = back.split_once('?').ok_or(Returned::Bad)?;
        if at != c.redirect_uri {
            return Err(Returned::Bad);
        }
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        let one = |k: &str| {
            let mut it = pairs.iter().filter(|(n, _)| n == k);
            match (it.next(), it.next()) {
                (Some((_, v)), None) => Ok(Some(v.as_str())),
                (None, _) => Ok(None),
                _ => Err(Returned::Bad),
            }
        };
        if one("state")? != Some(self.state.as_str()) {
            return Err(Returned::Bad);
        }
        if let Some(e) = one("error")? {
            return Err(if e == "access_denied" { Returned::Cancelled } else { Returned::Refused(e.chars().take(64).collect()) });
        }
        match one("code")? {
            Some(code) if !code.is_empty() && code.len() <= MAX_CODE && code.bytes().all(|b| b.is_ascii_graphic()) => Ok(code.to_string()),
            _ => Err(Returned::Bad),
        }
    }
}

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod tests;
