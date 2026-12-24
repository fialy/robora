//! A push that panics half-way (hub-poisoned-lock): nothing of it is
//! kept, in memory or in SQLite, and the hub's lock, poisoned by it, is
//! taken again: the next push and pull work, the Mac's own sync too.

mod common;

use common::*;
use learning_skills_hub::testing::{Tripwire, fake_hub};
use learning_skills_hub::{Hub, LocalTransport, MemStorage, SharedHub, SqliteStorage, Storage, lock};
use learning_skills_store::change::Change;
use learning_skills_sync::{PushResult, Transport};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// `n` changes, as a device makes them.
fn changes(n: usize) -> Vec<Change> {
    let mut d = Device::new(&fake_hub(LIBRARY), "Author");
    for i in 0..n {
        d.create(&format!("SYNC TEST {i}"), None, "Text.");
    }
    learning_skills_store::log::pending(&d.conn).unwrap().into_iter().map(|(c, _, _)| c).collect()
}

fn db(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-poisoned-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("hub.db")
}

fn rows(s: &dyn Storage) -> usize {
    s.read("local", LIBRARY, 0, 1000, 1 << 24).unwrap().0.len()
}

/// In memory and in SQLite: a push that panics after writing a change
/// keeps none of it, and the next push goes.
#[test]
fn a_push_that_panics_half_way_keeps_nothing_and_the_next_goes() {
    let cs = changes(2);
    let storages: Vec<(&str, Box<dyn Storage>)> = vec![("memory", Box::new(MemStorage::default())), ("sqlite", Box::new(SqliteStorage::open(&db("half")).unwrap()))];
    for (what, mut s) in storages {
        let r = catch_unwind(AssertUnwindSafe(|| {
            s.atomically(&mut |s| {
                s.append("local", LIBRARY, &cs[0], Some(1))?;
                panic!("half-way")
            })
        }));
        assert!(r.is_err(), "{what}: it panicked");
        assert_eq!(rows(s.as_ref()), 0, "{what}: the half-written change is there");
        assert_eq!(s.rev("local", LIBRARY, &cs[0].uid).unwrap(), None, "{what}: its version is there");
        s.atomically(&mut |s| {
            s.append("local", LIBRARY, &cs[1], None)?;
            Ok(PushResult::default())
        })
        .unwrap_or_else(|e| panic!("{what}: the next push: {e}"));
        assert_eq!(rows(s.as_ref()), 1, "{what}");
    }
}

/// The hub's lock, poisoned by a push that panicked, is taken again by
/// `lock`; the next push and pull work, and the Mac's own sync too.
#[test]
fn a_hub_poisoned_by_a_panicking_push_syncs_again() {
    let path = db("lock");
    let trip = Arc::new(AtomicBool::new(true));
    let storage = Tripwire { inner: Box::new(SqliteStorage::open(&path).unwrap()), trip: trip.clone() };
    let hub: SharedHub = Arc::new(Mutex::new(Hub::new(Box::new(storage), "local", LIBRARY)));
    let cs = changes(3);
    let h = hub.clone();
    let first = cs[..2].to_vec();
    assert!(std::thread::spawn(move || h.lock().unwrap().push(&first)).join().is_err(), "it panicked");
    assert!(hub.is_poisoned());

    let got = lock(&hub).push(&cs[2..]).unwrap();
    assert!(got.stale.is_empty());
    assert!(!hub.is_poisoned(), "taken again, it's well");
    let pulled = LocalTransport { hub: hub.clone() }.pull(None, 100).unwrap();
    let ids: Vec<&str> = pulled.changes.iter().map(|c| c.change.id.as_str()).collect();
    assert_eq!(ids, [cs[2].id.as_str()], "only the push that ended");
    // The Mac's own sync, after another panic.
    trip.store(true, Ordering::SeqCst);
    let h = hub.clone();
    let again = cs[..2].to_vec();
    assert!(std::thread::spawn(move || h.lock().unwrap().push(&again)).join().is_err());
    LocalTransport { hub: hub.clone() }.push(&cs[..2]).unwrap();
    // Nothing half-written on disk either: another connection sees the three.
    let c = rusqlite::Connection::open(&path).unwrap();
    let n: i64 = c.query_row("SELECT COUNT(*) FROM hub_log", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 3);
}
