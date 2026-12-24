//! A note's slug comes only from `Library::create_note`, and so from its
//! creation in the hub's log. A device that read a delete for a note it
//! had never seen (the creation after it, as after a hub restore) keeps a
//! deletion record with no slug; the creation, when it comes, fills it in,
//! so the note brought back has the same slug on every device.

use learning_skills_engine::Engine;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use learning_skills_hub::{SharedHub, lock};
use learning_skills_store::change::{Change, Op};
use learning_skills_store::hlc::Hlc;
use learning_skills_store::log::new_uid;
use rusqlite::Connection;

const LIB: &str = "lib-slug";

struct Device {
    engine: Engine,
    side: Connection,
    t: FakeTransport,
}

fn device(hub: &SharedHub, dir: &std::path::Path, name: &str) -> Device {
    let db = dir.join(format!("{name}.db"));
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some(LIB)).unwrap();
    }
    let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
    Device { engine, side: Connection::open(&db).unwrap(), t: FakeTransport::new(hub.clone()) }
}

fn slug_of(d: &Device, uid: &str) -> Option<String> {
    d.side.query_row("SELECT slug FROM cards WHERE uid = ?", [uid], |r| r.get(0)).ok()
}

/// The Mac's note and its creation, as the hub has it.
fn made_on_the_mac(dir: &std::path::Path) -> (Device, Change) {
    let hub = fake_hub(LIB);
    let mac = device(&hub, dir, "SYNC TEST Mac");
    mac.engine.create_note(None, "SYNC TEST slug".into()).unwrap();
    mac.engine.sync_via(&mac.t, true, 800).unwrap();
    let pulled = lock(&hub).pull(None, 100).unwrap();
    let created = pulled.changes.into_iter().map(|p| p.change).find(|c| matches!(c.op, Op::NoteCreated { .. })).expect("its creation");
    (mac, created)
}

/// A change by another phone to the note, `ms` after its creation.
fn later(created: &Change, ms: u64, op: Op) -> Change {
    let at = Hlc::parse(&created.hlc).unwrap();
    let hlc = Hlc::tick(Some(&at), at.wall_ms + ms, "phone-x").to_string();
    Change::new(new_uid(), "phone-x".into(), "SYNC TEST iPhone".into(), hlc, LIB.into(), op)
}

fn body_of(created: &Change) -> String {
    match &created.op {
        Op::NoteCreated { body, .. } => body.clone(),
        _ => unreachable!(),
    }
}

/// A delete, then the note's creation, then an edit that brings it back
/// (an edit never loses to a delete): the device that read them in that
/// order has the Mac's slug, not one made up for a note it hadn't seen.
#[test]
fn a_note_whose_delete_came_before_its_creation_gets_its_own_slug_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mac, created) = made_on_the_mac(dir.path());
    let uid = created.uid.clone();
    let real = slug_of(&mac, &uid).unwrap();
    assert!(!real.starts_with("u-"), "{real}");

    let deleted = later(&created, 1_000, Op::NoteDeleted { uid: uid.clone() });
    let edited = later(&created, 2_000, Op::NoteBodySet { uid: uid.clone(), base_rev: 1, body: body_of(&created) });
    let hub = fake_hub(LIB);
    let r = lock(&hub).push(&[deleted, created.clone(), edited]).unwrap();
    assert!(r.stale.is_empty(), "{r:?}");

    let ipad = device(&hub, dir.path(), "SYNC TEST iPad");
    ipad.engine.sync_via(&ipad.t, true, 800).unwrap();
    assert_eq!(slug_of(&ipad, &uid), Some(real));
}

/// A note that already has a made-up slug keeps it: only an empty slug is
/// filled in, and nothing renames a slug a note already has (links to it
/// keep working). This test pins only that. The order it sets up (an edit
/// in the hub's log before the note's creation) ends with this device on a
/// slug the others don't have, and no device sends it: a note's creation
/// goes in an earlier batch than its edits, and a start over sends the
/// creation of a note the hub lost before anything else of it. The hub
/// itself would take it (an edit over version 0 of a note it hasn't), so
/// it's set up by hand here.
#[test]
fn a_note_that_already_has_a_made_up_slug_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mac, created) = made_on_the_mac(dir.path());
    let uid = created.uid.clone();
    let real = slug_of(&mac, &uid).unwrap();

    let deleted = later(&created, 1_000, Op::NoteDeleted { uid: uid.clone() });
    let edited = later(&created, 2_000, Op::NoteBodySet { uid: uid.clone(), base_rev: 0, body: body_of(&created) });
    let hub = fake_hub(LIB);
    let r = lock(&hub).push(&[deleted, edited]).unwrap();
    assert!(r.stale.is_empty(), "{r:?}");
    let ipad = device(&hub, dir.path(), "SYNC TEST iPad");
    ipad.engine.sync_via(&ipad.t, true, 800).unwrap();
    let made_up = slug_of(&ipad, &uid).expect("brought back by the edit");
    assert!(made_up.starts_with("u-"), "{made_up}");

    lock(&hub).push(&[created]).unwrap();
    ipad.engine.sync_via(&ipad.t, true, 800).unwrap();
    assert_eq!(slug_of(&ipad, &uid), Some(made_up.clone()));
    assert_ne!(made_up, real);
}
