//! The hub on the local network: an HTTP server (the Mac app runs it), the
//! client transport phones use, pairing, and the Bonjour advertisement.
//!
//! The client speaks HTTPS (rustls, Mozilla's roots) to anything off the
//! local network, and refuses plain http there (`client.rs`). The Mac's
//! hub serves plain HTTP on the local network, and HTTPS beside it when
//! given a key (`tls.rs`): a device pinned to the Mac's key
//! (`HttpTransport::pinned`) talks to it only over TLS. Pairing is still
//! over HTTP until the QR pairing (docs/design/hub-tls.md §2).
//!
//! Protocol 1. Every request and response carries `X-Protocol: 1`; a
//! request with another version gets 426.
//! - `GET /v1/hello` → `{hub_id, name, protocol}`, no auth.
//! - `POST /v1/pair` `{code, device_id, device_name}` → `{token, hub_id, library_id}`.
//! - `POST /v1/changes` `{changes: [payload]}` → `{stale: [change id]}` (auth).
//! - `GET /v1/changes?after=&limit=` → `{changes: [{seq, id, payload}], next_cursor, has_more}` (auth).
//! - Errors: `{error, message}`; 401 bad token, 413 too big, 429 with `Retry-After`.

pub mod account;
pub mod oauth;
pub mod packs;
#[cfg(feature = "browse")]
pub mod browse;
pub mod client;
pub mod pairlink;
pub mod tls;
#[cfg(test)]
mod test_ports;
#[cfg(feature = "server")]
mod framer;
#[cfg(feature = "server")]
pub mod pairing;
#[cfg(feature = "server")]
pub mod relay;
#[cfg(feature = "server")]
pub mod server;

#[cfg(feature = "browse")]
pub use browse::{Found, browse};
pub use client::{HttpTransport, Hello, Paired, Upgraded, hello, pair, pair_with_link, rotate, token_hash, upgrade};
pub use client::relay_client::{RelayError, RelayLine, TurnEvent};
#[cfg(feature = "server")]
pub use pairing::PairedDevice;
#[cfg(feature = "server")]
pub use framer::BodyLimits;
#[cfg(feature = "server")]
pub use server::{HubServer, Options};
#[cfg(feature = "server")]
pub use tls::{HubKey, KeyStore, TlsOptions, is_key_error};
pub use tls::Pin;
pub use pairlink::{LinkError, PairLink};

pub const PROTOCOL: u32 = 1;
pub const PROTOCOL_HEADER: &str = "X-Protocol";
/// The Bonjour service phones browse for.
pub const SERVICE_TYPE: &str = "_lskills._tcp.local.";
/// At most this many changes, or bytes, in one push.
pub const MAX_PUSH_CHANGES: usize = 100;
pub const MAX_BODY_BYTES: usize = 2 << 20;
/// The longest body any route takes: the largest of the routes' own caps
/// (a push's, each kind of file's), so it follows them. The front refuses
/// a longer Content-Length at once (413), before the hub sees the request:
/// the hub's server sets aside the announced length to throw an unread
/// body away, and 2^60 bytes aborted the app.
pub const MAX_ANNOUNCED_BODY: u64 = largest(&[
    MAX_BODY_BYTES as u64,
    learning_skills_store::assets::MAX_BYTES,
    learning_skills_store::assets::MAX_SVG_BYTES,
    learning_skills_store::assets::MAX_RECORDING_BYTES,
]);

const fn largest(caps: &[u64]) -> u64 {
    let (mut i, mut top) = (0, 0);
    while i < caps.len() {
        if caps[i] > top {
            top = caps[i];
        }
        i += 1;
    }
    top
}
/// The most a client reads of one answer; past it the answer is refused,
/// nothing of it used. Hubs cap a pull at 4 MiB (`MAX_PULL_BYTES`).
pub const MAX_ANSWER_BYTES: usize = 64 << 20;
