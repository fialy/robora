//! A device's own move that the replay skips as a cycle (another device
//! moved the other way first): once it comes back from the hub, it's
//! done here like any other echo. Nothing stays pending, and it counts as
//! applied. Found by `sync_rules` (seed 1144).

use learning_skills_engine::Engine;
use learning_skills_hub::SharedHub;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use rusqlite::{Connection, OptionalExtension};

struct Device {
    engine: Engine,
    side: Connection,
    t: FakeTransport,
}

fn device(hub: &SharedHub, dir: &std::path::Path, name: &str) -> Device {
    let db = dir.join(format!("{name}.db"));
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some("lib-cycle")).unwrap();
    }
    let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
    Device { engine, side: Connection::open(&db).unwrap(), t: FakeTransport::new(hub.clone()) }
}

impl Device {
    fn sync(&self) {
        self.engine.sync_via(&self.t, true, 800).unwrap();
    }
    fn waiting(&self) -> Vec<String> {
        let mut stmt = self.side.prepare("SELECT kind FROM pending_changes").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }
    fn applied(&self, id: &str) -> bool {
        self.side.query_row("SELECT 1 FROM applied_changes WHERE change_id = ?", [id], |_| Ok(())).optional().unwrap().is_some()
    }
}

#[test]
fn an_own_move_skipped_as_a_cycle_is_done_when_it_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let hub = fake_hub("lib-cycle");
    let mac = device(&hub, dir.path(), "SYNC TEST Mac");
    let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
    let a = mac.engine.create_note(None, "SYNC TEST a".into()).unwrap();
    let b = mac.engine.create_note(None, "SYNC TEST b".into()).unwrap();
    mac.sync();
    phone.sync();
    assert!(mac.waiting().is_empty() && phone.waiting().is_empty());

    // The phone moves b under a first, then makes enough notes that its
    // move and the Mac's echo land in different apply chunks (50); then
    // the Mac moves a under b.
    phone.engine.move_note(b.clone(), Some(a.clone()), None).unwrap();
    for i in 0..60 {
        phone.engine.create_note(None, format!("SYNC TEST filler {i}")).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(5));
    mac.engine.move_note(a.clone(), Some(b.clone()), None).unwrap();
    let mac_move: String = mac
        .side
        .query_row("SELECT change_id FROM pending_changes WHERE kind = 'moved'", [], |r| r.get(0))
        .unwrap();

    // The phone's move reaches the hub first. The Mac pushes its own and
    // pulls: the first chunk brings the phone's move (the Mac's own is now
    // a cycle, skipped), a later one its own move back.
    phone.sync();
    mac.sync();
    phone.sync();
    mac.sync();

    assert_eq!(mac.engine.pending().unwrap().count, 0, "still waiting on the Mac: {:?}", mac.waiting());
    assert!(mac.applied(&mac_move), "the Mac's own move came back but isn't marked applied");
    // The phone skipped the Mac's move as a cycle too. Everything pulled
    // again (a crash before the cursor) changes nothing and applies
    // nothing twice.
    let skipped: Option<String> =
        phone.side.query_row("SELECT reason FROM parked WHERE change_id = ?", [&mac_move], |r| r.get(0)).optional().unwrap();
    assert_eq!(skipped.as_deref(), Some("cycle"));
    let before = phone.engine.tree().unwrap();
    phone.side.execute("DELETE FROM meta WHERE key = ?", [learning_skills_store::log::META_CURSOR]).unwrap();
    phone.sync();
    assert_eq!(phone.engine.tree().unwrap(), before);
    assert!(phone.waiting().is_empty(), "pulling again made changes: {:?}", phone.waiting());

    // Both devices agree: b under a (the earlier move), a at the top.
    for d in [&mac, &phone] {
        let tree = d.engine.tree().unwrap();
        let parent = |u: &str| tree.iter().find(|r| r.uid == u).unwrap().parent_uid.clone();
        assert_eq!((parent(&a), parent(&b)), (None, Some(a.clone())));
    }
}
