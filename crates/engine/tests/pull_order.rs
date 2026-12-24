//! The hub's order is the contract: a pulled batch out of order is
//! refused whole. Nothing of it is applied, the cursor stays, and the
//! next round pulls it again. (Applying one reordered could leave a
//! device apart for good: sync_rules, seed 1044.)

use learning_skills_engine::Engine;
use learning_skills_hub::SharedHub;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use rusqlite::Connection;

struct Device {
    engine: Engine,
    side: Connection,
    t: FakeTransport,
}

fn device(hub: &SharedHub, dir: &std::path::Path, name: &str) -> Device {
    let db = dir.join(format!("{name}.db"));
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some("lib-order")).unwrap();
    }
    let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
    Device { engine, side: Connection::open(&db).unwrap(), t: FakeTransport::new(hub.clone()) }
}

impl Device {
    fn applied(&self) -> i64 {
        self.side.query_row("SELECT count(*) FROM applied_changes", [], |r| r.get(0)).unwrap()
    }
    fn cursor(&self) -> Option<String> {
        learning_skills_store::read_meta_in(&self.side, learning_skills_store::log::META_CURSOR)
    }
}

#[test]
fn a_batch_out_of_order_is_refused_whole_and_pulled_again() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-order");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    let mut uids: Vec<String> = vec![];
    for i in 0..20 {
        let p = (i % 3 == 1).then(|| uids[i - 1].clone());
        uids.push(mac.engine.create_note(p, format!("SYNC TEST n{i}")).unwrap());
    }
    mac.engine.rename(uids[0].clone(), "SYNC TEST renamed".into()).unwrap();
    mac.engine.delete(uids[3].clone()).unwrap();
    mac.engine.sync_via(&mac.t, true, 800).unwrap();

    phone.t.faults.borrow_mut().shuffle = true;
    let err = phone.engine.sync_via(&phone.t, true, 800).unwrap_err();
    assert!(format!("{err:?}").contains("out of order"), "{err:?}");
    assert!(phone.engine.tree().unwrap().is_empty(), "part of a refused batch was applied");
    assert_eq!(phone.applied(), 0);
    assert_eq!(phone.cursor(), None, "the cursor moved");

    // The next round, in order, brings everything.
    phone.engine.sync_via(&phone.t, true, 800).unwrap();
    let tree = |d: &Device| d.engine.tree().unwrap().into_iter().map(|r| (r.uid, r.slug, r.parent_uid, r.title)).collect::<Vec<_>>();
    assert_eq!(tree(&phone), tree(&mac));
    // 20, less the one deleted and the child under it.
    assert_eq!(tree(&phone).len(), 18);
}

/// A hub that keeps sending its batch out of order: every round says so in
/// the same plain words (never a silent stall), nothing of it is applied,
/// and this device's own changes still reach the hub (the push comes
/// before the pull).
#[test]
fn a_hub_that_keeps_sending_out_of_order_is_told_every_round_and_ours_still_go_up() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-order");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    for i in 0..10 {
        mac.engine.create_note(None, format!("SYNC TEST mac {i}")).unwrap();
    }
    mac.engine.sync_via(&mac.t, true, 800).unwrap();

    let mut sent = vec![];
    phone.t.faults.borrow_mut().keep_shuffling = true;
    for round in 0..4 {
        sent.push(phone.engine.create_note(None, format!("SYNC TEST phone {round}")).unwrap());
        let err = format!("{}", phone.engine.sync_via(&phone.t, true, 800).unwrap_err());
        assert!(err.contains("the hub sent its changes out of order") && err.contains("nothing was applied"), "round {round}: {err}");
        assert_eq!(phone.applied(), 0, "round {round}: part of a refused batch was applied");
        assert_eq!(phone.cursor(), None, "round {round}: the cursor moved");
    }
    // Each of the phone's notes reached the hub, refused pulls or not.
    mac.engine.sync_via(&mac.t, true, 800).unwrap();
    let on_mac: Vec<String> = mac.engine.tree().unwrap().into_iter().map(|r| r.uid).collect();
    for uid in &sent {
        assert!(on_mac.contains(uid), "the phone's {uid} never went up");
    }
}

/// A hub that went back (restored from an older backup, or its log reset)
/// no longer has the change at the device's cursor: it says "start over"
/// (docs/design/hub-went-back.md), not an empty batch the order check
/// could refuse. The device reads it from the start and sends what it
/// lacks: here, all five notes.
#[test]
fn a_hub_that_went_back_says_start_over_and_gets_everything_again() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-order");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    for i in 0..5 {
        mac.engine.create_note(None, format!("SYNC TEST n{i}")).unwrap();
    }
    mac.engine.sync_via(&mac.t, true, 800).unwrap();
    phone.engine.sync_via(&phone.t, true, 800).unwrap();
    phone.cursor().expect("a cursor");

    let reset_hub = fake_hub("lib-order");
    let reset = FakeTransport::new(reset_hub.clone());
    let r = phone.engine.sync_via(&reset, true, 800).expect("the start over");
    assert_eq!(r.pushed, 5, "{r:?}");
    assert!(r.started_over, "{r:?}");
    assert_eq!(r.notes_sent_back, 5, "{r:?}");
    let fresh = device(&reset_hub, dir.path(), "SYNC TEST iPad");
    fresh.engine.sync_via(&fresh.t, true, 800).unwrap();
    let titles = |d: &Device| d.engine.tree().unwrap().into_iter().map(|r| r.title).collect::<Vec<_>>();
    assert_eq!(titles(&fresh), titles(&mac));
}
