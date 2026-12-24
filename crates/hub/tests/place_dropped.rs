//! losses-said.md part 2: a note moved on two devices to other places,
//! where the later move wins by clock, says so on the device that can
//! tell (`Event::PlaceDropped`), by `TitleDropped`'s "sure" rule. A
//! move made after seeing ours says nothing (the known limit).

mod common;

use common::*;
use learning_skills_hub::testing::fake_hub;
use learning_skills_sync::{Event, SyncReport};

/// The round's `PlaceDropped`: (note, kept parent, dropped parent, ours
/// lost, device).
type Said = (String, Option<String>, Option<String>, bool, String);

fn dropped(r: &SyncReport) -> Vec<Said> {
    r.events
        .iter()
        .filter_map(|e| match e {
            Event::PlaceDropped { uid, kept_parent, dropped_parent, ours_lost, device } => {
                Some((uid.clone(), kept_parent.clone(), dropped_parent.clone(), *ours_lost, device.clone()))
            }
            _ => None,
        })
        .collect()
}

/// So the next change made has a later clock.
fn later() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

/// The Mac and the phone, with a note and two parents on both.
fn two() -> (Device, Device, String, String, String) {
    let hub = fake_hub(LIBRARY);
    let (mut mac, phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"));
    let note = mac.create("SYNC TEST note", None, "text");
    let a = mac.create("SYNC TEST parent A", None, "a");
    let b = mac.create("SYNC TEST parent B", None, "b");
    mac.sync();
    phone.sync();
    (mac, phone, note, a, b)
}

/// Test 4: both move the note, the phone's later. The Mac, pushing its
/// move in the round the phone's comes in, says its place was dropped;
/// the phone, getting the earlier one, says its own was kept.
#[test]
fn both_move_a_note_and_each_side_says_what_lost() {
    let (mut mac, mut phone, note, a, b) = two();
    assert!(mac.move_to(&note, Some(&a), 0));
    later();
    assert!(phone.move_to(&note, Some(&b), 0));
    assert!(dropped(&phone.sync()).is_empty(), "nothing in yet");
    let at_mac = dropped(&mac.sync());
    assert_eq!(at_mac, [(note.clone(), Some(b.clone()), Some(a.clone()), true, "iPhone".to_string())]);
    let at_phone = dropped(&phone.sync());
    assert_eq!(at_phone, [(note.clone(), Some(b.clone()), Some(a.clone()), false, "Mac".to_string())]);
    // Placed as before: under the later one, on both.
    assert_eq!(mac.parent(&note).as_deref(), Some(b.as_str()));
    assert_eq!(phone.parent(&note).as_deref(), Some(b.as_str()));
    // And the next round says nothing more.
    assert!(dropped(&mac.sync()).is_empty() && dropped(&phone.sync()).is_empty());
}

/// The known limit: a move made after seeing ours, coming in a later
/// round, is an ordinary move and says nothing.
#[test]
fn a_move_made_after_seeing_ours_says_nothing() {
    let (mut mac, mut phone, note, a, b) = two();
    assert!(mac.move_to(&note, Some(&a), 0));
    mac.sync();
    phone.sync();
    later();
    assert!(phone.move_to(&note, Some(&b), 0));
    phone.sync();
    assert!(dropped(&mac.sync()).is_empty());
    assert_eq!(mac.parent(&note).as_deref(), Some(b.as_str()));
}

/// A move on one device only, and our own move coming back: nothing.
#[test]
fn a_move_on_one_device_says_nothing() {
    let (mut mac, phone, note, a, _) = two();
    assert!(mac.move_to(&note, Some(&a), 0));
    assert!(dropped(&mac.sync()).is_empty());
    assert!(dropped(&phone.sync()).is_empty());
    assert!(dropped(&mac.sync()).is_empty());
}

/// Both moved it to the same place: nothing lost, nothing said.
#[test]
fn the_same_move_on_both_says_nothing() {
    let (mut mac, mut phone, note, a, _) = two();
    assert!(mac.move_to(&note, Some(&a), 0));
    later();
    assert!(phone.move_to(&note, Some(&a), 0));
    phone.sync();
    // The same parent (the order keys may differ: each device makes its own).
    assert!(dropped(&mac.sync()).is_empty());
    assert!(dropped(&phone.sync()).is_empty());
}

/// Test 8: the same batch applied twice gives the event once (a change
/// applied already is skipped before it's looked at).
#[test]
fn the_same_batch_twice_says_it_once() {
    let (mut mac, mut phone, note, a, b) = two();
    assert!(mac.move_to(&note, Some(&a), 0));
    later();
    assert!(phone.move_to(&note, Some(&b), 0));
    phone.sync();
    let once = dropped(&phone.sync());
    assert!(once.is_empty());
    mac.sync();
    let first = dropped(&phone.sync());
    assert_eq!(first.len(), 1);
    // Pulled again from before: nothing new.
    learning_skills_store::write_meta_in(&phone.conn, learning_skills_store::log::META_CURSOR, "0").unwrap();
    assert!(dropped(&phone.sync()).is_empty());
}

/// Two devices' moves lose to the Mac's in one batch: each is said, once,
/// with its own device (sync rule: nothing is dropped silently).
#[test]
fn two_devices_moves_in_one_batch_are_each_said() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone, mut pad) = (Device::new(&hub, "Mac"), Device::new(&hub, "iPhone"), Device::new(&hub, "iPad"));
    let note = mac.create("SYNC TEST note", None, "text");
    let a = mac.create("SYNC TEST parent A", None, "a");
    let b = mac.create("SYNC TEST parent B", None, "b");
    let c = mac.create("SYNC TEST parent C", None, "c");
    mac.sync();
    phone.sync();
    pad.sync();
    assert!(phone.move_to(&note, Some(&a), 0));
    later();
    assert!(pad.move_to(&note, Some(&b), 0));
    later();
    assert!(mac.move_to(&note, Some(&c), 0));
    phone.sync();
    pad.sync();
    assert_eq!(
        dropped(&mac.sync()),
        [(note.clone(), Some(c.clone()), Some(a.clone()), false, "iPhone".to_string()), (note.clone(), Some(c.clone()), Some(b.clone()), false, "iPad".to_string())]
    );
    assert_eq!(mac.parent(&note).as_deref(), Some(c.as_str()));
}
