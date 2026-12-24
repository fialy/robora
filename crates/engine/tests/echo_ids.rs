//! A pulled change is ours when it's made here or its id waits here
//! (sync/src/apply.rs, `apply_one`): one of ours another device sent again
//! after the hub went back. Another device's own change never is: its id
//! is a fresh UUIDv7 (`log::new_uid`), never one waiting here, so it's
//! applied whatever waits here (docs/design/hub-went-back.md, "Whose
//! change is it").

use learning_skills_engine::Engine;
use learning_skills_hub::SharedHub;
use learning_skills_hub::testing::{FakeTransport, fake_hub};
use proptest::prelude::*;
use std::collections::HashSet;

struct Device {
    engine: Engine,
    t: FakeTransport,
}

fn device(hub: &SharedHub, dir: &std::path::Path, name: &str) -> Device {
    let db = dir.join(format!("{name}.db"));
    {
        let conn = learning_skills_store::open_at(&db).unwrap();
        learning_skills_store::log::enable_sync(&conn, Some("lib-echo")).unwrap();
    }
    let engine = Engine::open(db.to_string_lossy().into_owned(), name.into()).unwrap();
    Device { engine, t: FakeTransport::new(hub.clone()) }
}

impl Device {
    fn sync(&self) {
        self.engine.sync_via(&self.t, true, 400).unwrap();
    }
    fn titles(&self) -> HashSet<(String, String)> {
        self.engine.tree().unwrap().into_iter().map(|r| (r.uid, r.title)).collect()
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// Whatever the phone has waiting (renames and new notes not sent
    /// yet), every change the Mac made comes in and shows, and every one
    /// of the phone's goes out: none is taken for another's.
    #[test]
    fn another_device_s_change_is_never_taken_for_ours(
        phone_renames in proptest::collection::vec(any::<bool>(), 1..7),
        phone_new in 0usize..4,
        mac_new in 0usize..4,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let hub = fake_hub("lib-echo");
        let phone = device(&hub, dir.path(), "SYNC TEST iPhone");
        let mac = device(&hub, dir.path(), "SYNC TEST Mac");
        let uids: Vec<String> = (0..phone_renames.len()).map(|i| phone.engine.create_note(None, format!("SYNC TEST n{i}")).unwrap()).collect();
        phone.sync();
        mac.sync();

        // Waiting on the phone, not sent.
        for (i, mine) in phone_renames.iter().enumerate() {
            if *mine {
                phone.engine.rename(uids[i].clone(), format!("SYNC TEST phone {i}")).unwrap();
            }
        }
        for i in 0..phone_new {
            phone.engine.create_note(None, format!("SYNC TEST phone new {i}")).unwrap();
        }
        // The Mac's, on the other notes, sent first.
        for (i, mine) in phone_renames.iter().enumerate() {
            if !*mine {
                mac.engine.rename(uids[i].clone(), format!("SYNC TEST mac {i}")).unwrap();
            }
        }
        for i in 0..mac_new {
            mac.engine.create_note(None, format!("SYNC TEST mac new {i}")).unwrap();
        }
        mac.sync();
        phone.sync();
        phone.sync();
        mac.sync();

        let (on_phone, on_mac) = (phone.titles(), mac.titles());
        prop_assert_eq!(&on_phone, &on_mac, "the two agree");
        let titles: HashSet<&str> = on_phone.iter().map(|(_, t)| t.as_str()).collect();
        for (i, mine) in phone_renames.iter().enumerate() {
            let want = if *mine { format!("SYNC TEST phone {i}") } else { format!("SYNC TEST mac {i}") };
            prop_assert!(titles.contains(want.as_str()), "{} is missing: {:?}", want, titles);
        }
        for i in 0..mac_new {
            let want = format!("SYNC TEST mac new {i}");
            prop_assert!(titles.contains(want.as_str()), "the Mac's new note {}", want);
        }
        for i in 0..phone_new {
            let want = format!("SYNC TEST phone new {i}");
            prop_assert!(titles.contains(want.as_str()), "the phone's new note {}", want);
        }
        prop_assert_eq!(phone.engine.pending().unwrap().count, 0, "nothing of the phone's still waits");
    }
}

/// Ids made on one device, even from several threads at once, are all
/// different: the threads share uuid's v7 counter. (Two devices' ids
/// matching is an argument from the random bits, which no test can show:
/// hub-went-back.md, "Whose change is it".)
#[test]
fn change_ids_made_at_once_never_collide() {
    let ids: Vec<String> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..4).map(|_| s.spawn(|| (0..50_000).map(|_| learning_skills_store::log::new_uid()).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
}
