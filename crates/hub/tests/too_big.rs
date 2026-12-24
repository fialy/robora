//! A note change too large for the hub (HTTP 413): it stays pending, the
//! rest of the round goes on, and once the note is shorter it goes.

mod common;

use common::*;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_store::{now, read_library, save_changes_in};
use learning_skills_sync::{Change, Fetched, PullResult, PushResult, SyncReport, Transport, TransportError, sync_once};
use rusqlite::Connection;
use std::cell::RefCell;

/// The hub's size limit, smaller for the tests: a push over `max` bytes
/// of changes is refused as the real hub refuses one over 2 MiB.
/// `during` runs while the first refused push is on the wire.
struct Limit<'a> {
    inner: &'a FakeTransport,
    max: usize,
    during: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
    refused: RefCell<usize>,
}

impl<'a> Limit<'a> {
    fn new(inner: &'a FakeTransport) -> Limit<'a> {
        Limit { inner, max: 50_000, during: RefCell::new(None), refused: RefCell::new(0) }
    }
}

impl Transport for Limit<'_> {
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        let bytes: usize = changes.iter().map(|c| c.to_json().len()).sum();
        if bytes > self.max {
            if let Some(f) = self.during.borrow_mut().take() {
                f();
            }
            *self.refused.borrow_mut() += 1;
            return Err(TransportError::TooBig("at most 2 MiB per push".into()));
        }
        self.inner.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, png_width: Option<u32>) -> Result<Option<Fetched>, TransportError> {
        self.inner.get_asset(name, png_width)
    }
}

/// Note `uid`'s text set through the real save path, on `conn` alone (so
/// it can run while a round holds the device).
fn set_text(conn: &Connection, uid: &str, text: &str) {
    let mut lib = read_library(conn).unwrap();
    let id = lib
        .roots()
        .iter()
        .copied()
        .find(|&id| {
            conn.query_row("SELECT uid FROM cards WHERE id = ?", [id.0 as i64], |r| r.get::<_, String>(0)).unwrap() == uid
        })
        .unwrap();
    lib.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(text);
    lib.mark_dirty(id);
    save_changes_in(conn, &mut lib, now()).unwrap();
}

/// Each of note `uid`'s pending changes: (kind, sent, body length).
fn pending_of(conn: &Connection, uid: &str) -> Vec<(String, bool, usize)> {
    conn.prepare("SELECT kind, sent, payload FROM pending_changes WHERE uid = ? AND pushed = 0 ORDER BY rowid")
        .unwrap()
        .query_map([uid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? == 1, r.get::<_, String>(2)?)))
        .unwrap()
        .map(|r| {
            let (kind, sent, payload) = r.unwrap();
            (kind, sent, payload.len())
        })
        .collect()
}

fn big() -> String {
    "word ".repeat(30_000) // 150 kB: over the test hub's 50 kB
}

fn round(d: &Device, t: &Limit) -> SyncReport {
    sync_once(&d.conn, t).expect("a too-big note doesn't fail the round")
}

#[test]
fn a_body_too_big_is_named_kept_pending_and_the_rest_still_goes() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Phone"), Device::new(&hub, "Mac"));
    let n = a.create("Big", None, "short");
    settle(&[&a, &b]);
    set_text(&a.conn, &n, &big());
    let other = a.create("Other", None, "made after");
    let t = Limit::new(&a.t);
    let r = round(&a, &t);
    assert_eq!(r.too_big, std::slice::from_ref(&n), "the round names the note");
    let p = pending_of(&a.conn, &n);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(!p[0].1, "back to unsent: the next edit goes into it");
    b.sync();
    assert_eq!(b.texts(&other), ["made after"], "the other note went anyway");
    assert_eq!(b.texts(&n), ["short"]);

    set_text(&a.conn, &n, "shorter now");
    assert_eq!(pending_of(&a.conn, &n).len(), 1, "the edit went into the refused change");
    let r = round(&a, &t);
    assert!(r.too_big.is_empty());
    b.sync();
    assert_eq!(b.texts(&n), ["shorter now"]);
    assert_eq!(a.pending(), 0);
}

#[test]
fn an_edit_while_the_oversized_push_is_on_the_wire_folds_into_it() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Phone"), Device::new(&hub, "Mac"));
    let n = a.create("Big", None, "short");
    settle(&[&a, &b]);
    set_text(&a.conn, &n, &big());
    let mut t = Limit::new(&a.t);
    let (conn, uid) = (&a.conn, n.clone());
    t.during = RefCell::new(Some(Box::new(move || set_text(conn, &uid, &format!("{} more", big())))));
    let r = round(&a, &t);
    assert_eq!(r.too_big, std::slice::from_ref(&n));
    let p = pending_of(&a.conn, &n);
    assert_eq!(p.len(), 1, "the edit made during the push folded into the refused change: {p:?}");
    assert!(!p[0].1);

    set_text(&a.conn, &n, "short again");
    assert_eq!(pending_of(&a.conn, &n).len(), 1);
    let r = round(&a, &t);
    assert!(r.too_big.is_empty());
    b.sync();
    assert_eq!(b.texts(&n), ["short again"]);
    assert_eq!(a.pending(), 0);
}

#[test]
fn a_new_note_too_big_is_created_once_it_is_shorter() {
    let hub = fake_hub(LIBRARY);
    let (mut a, b) = (Device::new(&hub, "Phone"), Device::new(&hub, "Mac"));
    let n = a.create("Pasted", None, &big());
    let t = Limit::new(&a.t);
    let r = round(&a, &t);
    assert_eq!(r.too_big, std::slice::from_ref(&n));
    set_text(&a.conn, &n, "just the start");
    let p = pending_of(&a.conn, &n);
    assert_eq!(p.iter().filter(|c| c.0 == "created").count(), 1, "{p:?}");
    assert!(p.iter().all(|c| c.0 != "body"), "the edit went into the creation: {p:?}");
    round(&a, &t);
    b.sync();
    assert_eq!(b.title(&n).as_deref(), Some("Pasted"));
    assert_eq!(b.texts(&n), ["just the start"]);
    assert_eq!(a.pending(), 0);
}
