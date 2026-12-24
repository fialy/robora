//! Protocol 2's refusals (design §3.2.6): the account is full (`402
//! over_plan`), the hub has moved (`409 moved`), the device was signed out
//! (`401 signed_out`). Each is a refusal: nothing is marked pushed, the
//! cursor stays, and once the refusal ends the changes go as usual.

mod common;

use common::*;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_store::{log, read_meta_in};
use learning_skills_sync::{Change, Fetched, PullResult, PushResult, Transport, TransportError, sync_once};
use std::cell::RefCell;

/// Every call refused with `error` while it's set.
struct Refusing<'a> {
    inner: &'a FakeTransport,
    error: RefCell<Option<TransportError>>,
}

impl Refusing<'_> {
    fn check(&self) -> Result<(), TransportError> {
        match self.error.borrow().clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl Transport for Refusing<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.check()?;
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.check()?;
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.check()?;
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.check()?;
        self.inner.get_asset(name, png_width)
    }
}

fn refusals() -> Vec<TransportError> {
    vec![
        TransportError::OverPlan("your account is full".into()),
        TransportError::Moved("https://sync.example.org".into()),
        TransportError::SignedOut,
    ]
}

fn unpushed(d: &Device) -> usize {
    log::pending(&d.conn).unwrap().iter().filter(|(_, _, pushed)| !pushed).count()
}

#[test]
fn a_refused_push_keeps_every_change_and_they_go_once_it_ends() {
    for refusal in refusals() {
        let hub = fake_hub(LIBRARY);
        let mut a = Device::new(&hub, "A");
        let b = Device::new(&hub, "B");
        let uid = a.create("Kept", None, "while refused");
        let waiting = unpushed(&a);
        assert!(waiting > 0);

        let t = Refusing { inner: &a.t, error: RefCell::new(Some(refusal.clone())) };
        let err = sync_once(&a.conn, &t).unwrap_err();
        assert!(err.to_string().contains(&refusal.to_string()), "{err} / {refusal}");
        assert_eq!(unpushed(&a), waiting, "{refusal:?}: nothing marked pushed");
        assert_eq!(hub.lock().unwrap().pull(None, 100).unwrap().changes.len(), 0, "{refusal:?}: nothing on the hub");

        *t.error.borrow_mut() = None;
        sync_once(&a.conn, &t).unwrap();
        assert_eq!(unpushed(&a), 0, "{refusal:?}");
        b.sync();
        assert_eq!(b.texts(&uid), ["while refused"], "{refusal:?}");
    }
}

#[test]
fn a_refused_pull_leaves_the_cursor() {
    for refusal in refusals() {
        let hub = fake_hub(LIBRARY);
        let mut a = Device::new(&hub, "A");
        let b = Device::new(&hub, "B");
        a.create("First", None, "one");
        a.sync();
        b.sync();
        let cursor = read_meta_in(&b.conn, log::META_CURSOR);
        a.create("Second", None, "two");
        a.sync();

        let t = Refusing { inner: &b.t, error: RefCell::new(Some(refusal.clone())) };
        assert!(sync_once(&b.conn, &t).is_err(), "{refusal:?}");
        assert_eq!(read_meta_in(&b.conn, log::META_CURSOR), cursor, "{refusal:?}");
        assert_eq!(b.uids().len(), 1, "{refusal:?}");
    }
}

#[test]
fn the_refusals_say_what_happened() {
    assert_eq!(TransportError::SignedOut.to_string(), "signed out: this device was removed from the account; sign in again");
    assert_eq!(TransportError::OverPlan("storage is full".into()).to_string(), "the account is full (storage is full)");
    assert_eq!(TransportError::Moved("https://sync.example.org".into()).to_string(), "the library moved to https://sync.example.org");
}
