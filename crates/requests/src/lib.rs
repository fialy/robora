//! The one way a request is sent, in the apps and on the server.
//!
//! `ureq` 2.12 (the last 2.x) can panic while it reads a short reply: when
//! the other side has just closed the connection, setting the socket back
//! fails, and it `expect`s that it can't (`response.rs`, `stream_to_reader`).
//! In one of the Mac app's background jobs a panic closes the app. Here it
//! becomes an ordinary network error, so every caller does what it does for
//! a lost connection.
//!
//! Send with these, never with `ureq`'s own `call` or `send_…`
//! (`tests/one_way.rs` checks it).

// The error is `ureq`'s own, as its callers match on it.
#![allow(clippy::result_large_err)]

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use ureq::{Error, Request, Response};

thread_local! {
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

/// A request is being sent on this thread: a panic now is caught here, so
/// it isn't a crash to report.
pub fn sending() -> bool {
    SENDING.with(Cell::get)
}

pub trait Fetch {
    fn fetch(self) -> Result<Response, Error>;
    fn fetch_json(self, body: serde_json::Value) -> Result<Response, Error>;
    fn fetch_bytes(self, body: &[u8]) -> Result<Response, Error>;
    /// A body read as it goes (a file): set its Content-Length first, or
    /// it goes chunked.
    fn fetch_reader(self, body: &mut dyn std::io::Read) -> Result<Response, Error>;
    fn fetch_form(self, fields: &[(&str, &str)]) -> Result<Response, Error>;
}

impl Fetch for Request {
    fn fetch(self) -> Result<Response, Error> {
        caught(|| self.call())
    }

    fn fetch_json(self, body: serde_json::Value) -> Result<Response, Error> {
        caught(|| self.send_json(body))
    }

    fn fetch_bytes(self, body: &[u8]) -> Result<Response, Error> {
        caught(|| self.send_bytes(body))
    }

    fn fetch_reader(self, body: &mut dyn std::io::Read) -> Result<Response, Error> {
        caught(|| self.send(body))
    }

    fn fetch_form(self, fields: &[(&str, &str)]) -> Result<Response, Error> {
        caught(|| self.send_form(fields))
    }
}

fn caught(send: impl FnOnce() -> Result<Response, Error>) -> Result<Response, Error> {
    let before = SENDING.with(|s| s.replace(true));
    let r = catch_unwind(AssertUnwindSafe(send));
    SENDING.with(|s| s.set(before));
    r.unwrap_or_else(|_| Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the connection was closed during the reply").into()))
}
