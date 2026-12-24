//! A title from another device that loses to ours, or ours that loses to
//! one that came in (`docs/tasks/title-dropped-notice.md`): the later
//! title still wins, and the device that can tell says so
//! (`Event::TitleDropped`). Nothing about the stored or sent formats
//! changes.

mod common;

use common::*;
use learning_skills_hub::testing::fake_hub;
use learning_skills_sync::{Crash, Event, SyncReport};

/// The notices in a round: (uid, kept, dropped, device).
fn dropped(r: &SyncReport) -> Vec<(String, String, String, String)> {
    r.events
        .iter()
        .filter_map(|e| match e {
            Event::TitleDropped { uid, kept, dropped, device } => Some((uid.clone(), kept.clone(), dropped.clone(), device.clone())),
            _ => None,
        })
        .collect()
}

fn later() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

/// Two devices rename the same note offline, in both clock orders and
/// both push orders: at least one of them says so, every notice keeps
/// the later title and names the other device, and both end the same.
#[test]
fn two_renames_offline_at_least_one_device_says_so() {
    for earlier_is_mac in [true, false] {
        for earlier_pushes_first in [true, false] {
            let case = format!("earlier on the Mac: {earlier_is_mac}, the earlier pushes first: {earlier_pushes_first}");
            let hub = fake_hub(LIBRARY);
            let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
            let n = mac.create("Plants", None, "");
            settle(&[&mac, &phone]);
            {
                let (first, second) = if earlier_is_mac { (&mut mac, &mut phone) } else { (&mut phone, &mut mac) };
                first.rename(&n, "Earlier");
                later();
                second.rename(&n, "Later");
            }
            let (earlier, later_dev) = if earlier_is_mac { (&mac, &phone) } else { (&phone, &mac) };
            let order = if earlier_pushes_first { [earlier, later_dev, earlier] } else { [later_dev, earlier, later_dev] };
            let mut notices = vec![];
            for d in order {
                for (uid, kept, gone, device) in dropped(&d.sync()) {
                    assert_eq!((uid.as_str(), kept.as_str(), gone.as_str()), (n.as_str(), "Later", "Earlier"), "{case}");
                    let other = if d.name == "Mac" { "iPhone" } else { "Mac" };
                    assert_eq!(device, other, "{case}: it names the other device");
                    notices.push(d.name.clone());
                }
            }
            assert!(!notices.is_empty(), "{case}: nobody said so");
            settle(&[&mac, &phone]);
            assert_eq!(mac.title(&n).as_deref(), Some("Later"), "{case}");
            assert_eq!(phone.title(&n).as_deref(), Some("Later"), "{case}");
            assert_same(&[&mac, &phone]);
        }
    }
}

/// The device that pushed the earlier title in the same round as the
/// later one came in: it says its own was dropped.
#[test]
fn ours_pushed_this_round_and_a_later_one_came_in() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    later();
    phone.rename(&n, "Shrubs");
    assert!(dropped(&phone.sync()).is_empty(), "nothing came in yet");
    assert_eq!(dropped(&mac.sync()), vec![(n.clone(), "Shrubs".into(), "Trees".into(), "iPhone".into())]);
}

/// A device that reads the whole history, clashes and all, in whatever
/// order they came: no notice; it renamed nothing itself.
#[test]
fn a_new_device_reading_the_whole_history_says_nothing() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Earlier");
    later();
    phone.rename(&n, "Later");
    // The later one reaches the hub first: the earlier sits after it.
    phone.sync();
    mac.sync();
    let new = Device::new(&hub, "iPad");
    let r = new.sync();
    assert!(dropped(&r).is_empty(), "{:?}", dropped(&r));
    assert_eq!(new.title(&n).as_deref(), Some("Later"));
}

/// The same batch again (a crash after applying, then the next sync)
/// gives one notice at most, and the title stays.
#[test]
fn the_same_batch_twice_gives_one_notice_at_most() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    phone.rename(&n, "Earlier");
    later();
    mac.rename(&n, "Later");
    phone.sync();
    mac.sync_crash(Crash::AfterApply);
    let mut count = 0;
    for _ in 0..2 {
        count += dropped(&mac.sync()).len();
    }
    assert!(count <= 1, "{count} notices");
    assert_eq!(mac.title(&n).as_deref(), Some("Later"));
    // And an earlier crash's apply, if kept, never says it twice.
    let r = mac.sync();
    assert!(dropped(&r).is_empty());
}

/// The same title on both: nothing to say. An ordinary rename, one
/// device after the other: nothing either. Our own renames coming back
/// from the hub: nothing.
#[test]
fn no_notice_for_the_same_title_an_ordinary_rename_or_our_own() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    later();
    phone.rename(&n, "Trees");
    for d in [&mac, &phone, &mac, &phone] {
        assert!(dropped(&d.sync()).is_empty(), "the same title on both");
    }
    mac.rename(&n, "Oaks");
    for d in [&mac, &phone, &mac, &phone] {
        assert!(dropped(&d.sync()).is_empty(), "an ordinary rename");
    }
    phone.rename(&n, "Elms");
    phone.sync();
    later();
    phone.rename(&n, "Birches");
    for _ in 0..3 {
        assert!(dropped(&phone.sync()).is_empty(), "our own renames");
    }
    settle(&[&mac, &phone]);
    assert_same(&[&mac, &phone]);
}

/// The Mac's hub, as the Mac sees it in one round: renames refused
/// (marked stale, never stored) if `refuse_renames`; `before_pull` runs
/// once, between the push and the pull (a title typed while the round
/// runs).
struct Round<'a> {
    inner: &'a learning_skills_hub::testing::FakeTransport,
    refuse_renames: bool,
    before_pull: std::cell::RefCell<Option<Box<dyn FnOnce() + 'a>>>,
}

impl learning_skills_sync::Transport for Round<'_> {
    fn push(&self, changes: &[learning_skills_sync::Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
        use learning_skills_sync::Op;
        let (refused, sent): (Vec<_>, Vec<_>) = changes.iter().cloned().partition(|c| self.refuse_renames && matches!(c.op, Op::NoteRenamed { .. }));
        let mut r = self.inner.push(&sent)?;
        r.stale.extend(refused.into_iter().map(|c| c.id));
        Ok(r)
    }

    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        if let Some(f) = self.before_pull.borrow_mut().take() {
            f();
        }
        self.inner.pull(after, limit)
    }
}

fn rename_in(conn: &rusqlite::Connection, uid: &str, title: &str, clock: i64) {
    let mut lib = learning_skills_store::read_library(conn).unwrap();
    let id: i64 = conn.query_row("SELECT id FROM cards WHERE uid = ?", [uid], |r| r.get(0)).unwrap();
    lib.set_title(learning_skills_core::DocId(id as u64), title);
    learning_skills_store::save_changes_in(conn, &mut lib, clock).unwrap();
}

/// "Pushed this round" means taken by the hub: a rename it refused stays
/// ours, pending, and a later one that comes in says nothing of it.
#[test]
fn a_rename_the_hub_refused_is_not_counted_as_pushed() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    later();
    phone.rename(&n, "Shrubs");
    phone.sync();
    let t = Round { inner: &mac.t, refuse_renames: true, before_pull: Default::default() };
    let r = learning_skills_sync::sync_once(&mac.conn, &t).unwrap();
    assert!(dropped(&r).is_empty(), "{:?}", dropped(&r));
}

/// A title typed here while the round runs (after the push, before the
/// pull) isn't the one the hub took: a later one from the other device,
/// coming in that same round, doesn't call it dropped.
#[test]
fn a_title_typed_during_the_round_is_not_called_dropped() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    let (conn, uid) = (&mac.conn, n.clone());
    let typed_then_phone = move || {
        rename_in(conn, &uid, "Typed", 5000);
        later();
        phone.rename(&uid, "Shrubs");
        phone.sync();
    };
    let t = Round { inner: &mac.t, refuse_renames: false, before_pull: std::cell::RefCell::new(Some(Box::new(typed_then_phone))) };
    let r = learning_skills_sync::sync_once(&mac.conn, &t).unwrap();
    assert!(dropped(&r).is_empty(), "{:?}", dropped(&r));
    assert_eq!(mac.title(&n).as_deref(), Some("Shrubs"), "the later title won, as always");
}

/// Deleted on one device, renamed on the other: today's rule (an edit
/// beats a delete) as before, with no notice either way.
#[test]
fn deleted_on_one_and_renamed_on_the_other_says_nothing() {
    for delete_first in [true, false] {
        let hub = fake_hub(LIBRARY);
        let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
        let n = mac.create("Plants", None, "");
        settle(&[&mac, &phone]);
        if delete_first {
            mac.rename(&n, "Trees");
            mac.sync();
            later();
            phone.delete(&n);
        } else {
            phone.delete(&n);
            later();
            mac.rename(&n, "Trees");
        }
        for d in [&mac, &phone, &mac, &phone] {
            assert!(dropped(&d.sync()).is_empty(), "delete first: {delete_first}");
        }
        settle(&[&mac, &phone]);
        assert_same(&[&mac, &phone]);
    }
}

/// Renamed on both, and the one with the later title then deleted it.
/// Whether it comes back (an edit beats a delete) depends on the push
/// order, as today. A notice, where one is given, says the later title
/// was kept; and a device where the note was deleted says nothing (it
/// would speak of a note that may be gone).
#[test]
fn renamed_on_both_then_deleted_on_one_comes_back_with_the_later_title() {
    for phone_first in [true, false] {
        let hub = fake_hub(LIBRARY);
        let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
        let n = mac.create("Plants", None, "");
        settle(&[&mac, &phone]);
        phone.rename(&n, "Shrubs");
        later();
        mac.rename(&n, "Trees");
        mac.delete(&n);
        let order = if phone_first { [&phone, &mac, &phone, &mac] } else { [&mac, &phone, &mac, &phone] };
        for d in order {
            let deleted_here = d.title(&n).is_none();
            let got = dropped(&d.sync());
            assert!(!(deleted_here && !got.is_empty()), "the iPhone first: {phone_first}: {} had it deleted: {got:?}", d.name);
            for (_, kept, gone, _) in got {
                assert_eq!((kept.as_str(), gone.as_str()), ("Trees", "Shrubs"), "the iPhone first: {phone_first}");
            }
        }
        settle(&[&mac, &phone]);
        assert_same(&[&mac, &phone]);
        assert!(mac.title(&n).is_none_or(|t| t == "Trees"), "back, with the later title, or gone");
    }
}

/// One push holding two of our renames of a note, the later clock first
/// in the batch (it can't happen from the app today; a log written out
/// of order would do it): the one that counts as "ours, pushed" is the
/// latest, so a later title coming in still says ours was dropped.
#[test]
fn of_our_renames_in_one_push_the_latest_clock_counts() {
    use learning_skills_sync::{Change, Op};
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    // An older rename of ours, after it in the log.
    let (payload, hlc): (String, String) =
        mac.conn.query_row("SELECT payload, hlc FROM pending_changes WHERE uid = ? AND pushed = 0", [&n], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let mut older = Change::from_json(&payload).unwrap();
    let mut h = learning_skills_sync::hlc::Hlc::parse(&hlc).unwrap();
    h.wall_ms -= 1;
    older.hlc = h.to_string();
    older.id = format!("{}-older", older.id);
    if let Op::NoteRenamed { title, .. } = &mut older.op {
        *title = "Shrubs".into();
    }
    mac.conn
        .execute(
            "INSERT INTO pending_changes(change_id, hlc, payload, created_at, uid, kind) VALUES (?, ?, ?, 0, ?, 'renamed')",
            rusqlite::params![older.id, older.hlc, older.to_json(), n],
        )
        .unwrap();
    later();
    phone.rename(&n, "Oaks");
    phone.sync();
    let r = mac.sync();
    assert_eq!(dropped(&r), vec![(n.clone(), "Oaks".into(), "Trees".into(), "iPhone".into())]);
}

/// losses-said.md part 3, the first "sure" case on its own: an earlier
/// title from the other device comes in after ours was made here. Ours
/// stays, and the device that kept it says the other was dropped.
#[test]
fn an_earlier_title_coming_in_keeps_ours_and_says_so() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    phone.rename(&n, "Shrubs");
    later();
    mac.rename(&n, "Trees");
    assert!(dropped(&phone.sync()).is_empty(), "nothing came in yet");
    assert_eq!(dropped(&mac.sync()), vec![(n.clone(), "Trees".into(), "Shrubs".into(), "iPhone".into())]);
    settle(&[&mac, &phone]);
    assert_eq!(mac.title(&n).as_deref(), Some("Trees"));
    assert_eq!(phone.title(&n).as_deref(), Some("Trees"));
}

/// losses-said.md part 3, the known limit, pinned: our title went out in
/// an earlier round, and a later one made without seeing it comes in a
/// round after. It wins by clock, as always, but this device can't tell
/// it from a rename made after seeing ours, so it says nothing. (The
/// other device, getting ours as the earlier one, does say so.) Telling
/// them apart needs a base on the op: a protocol change, the owner's.
#[test]
fn a_later_title_made_without_seeing_ours_in_a_later_round_says_nothing_here() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let n = mac.create("Plants", None, "");
    settle(&[&mac, &phone]);
    mac.rename(&n, "Trees");
    assert!(dropped(&mac.sync()).is_empty(), "ours goes out in round 1");
    later();
    phone.rename(&n, "Shrubs");
    let at_phone = dropped(&phone.sync());
    assert_eq!(at_phone, vec![(n.clone(), "Shrubs".into(), "Trees".into(), "Mac".into())], "the phone can tell");
    assert!(dropped(&mac.sync()).is_empty(), "the limit: the Mac can't");
    assert_eq!(mac.title(&n).as_deref(), Some("Shrubs"));
}
