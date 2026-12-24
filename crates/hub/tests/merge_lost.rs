//! A block's formatting or place that loses to another device's later
//! change in a merge, with no "also edited" twin to show it, is said
//! (`Event::MergeLost`, losses-said.md part 1). The merged body is as it
//! was; only the device that merges can tell.

mod common;

use common::*;
use learning_skills_core::BlockKind;
use learning_skills_hub::testing::fake_hub;
use learning_skills_sync::merge::Lost;
use learning_skills_sync::{Event, SyncReport};

/// One `MergeLost`: (note, blocks, ours lost, device).
type Said = (String, Vec<(i64, Lost)>, bool, String);

fn lost(r: &SyncReport) -> Vec<Said> {
    r.events
        .iter()
        .filter_map(|e| match e {
            Event::MergeLost { uid, blocks, ours_lost, device } => Some((uid.clone(), blocks.clone(), *ours_lost, device.clone())),
            _ => None,
        })
        .collect()
}

fn later() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

/// Block `i` of note `uid` on `d` set to `kind`, its words kept.
fn restyle(d: &mut Device, uid: &str, i: usize, kind: BlockKind) -> i64 {
    let mut lib = d.lib();
    let id = d.id(uid).unwrap();
    let doc = lib.get_mut(id).unwrap();
    doc.blocks[i].kind = kind;
    let block = doc.blocks[i].id.0 as i64;
    lib.mark_dirty(id);
    d.save(lib);
    block
}

/// Note `uid`'s block `from` moved to index `to` on `d`.
fn reorder(d: &mut Device, uid: &str, from: usize, to: usize) -> i64 {
    let mut lib = d.lib();
    let id = d.id(uid).unwrap();
    let doc = lib.get_mut(id).unwrap();
    let b = doc.blocks.remove(from);
    let block = b.id.0 as i64;
    doc.blocks.insert(to, b);
    lib.mark_dirty(id);
    d.save(lib);
    block
}

/// 1: the phone makes a paragraph a heading, the Mac (later) a quote, the
/// words alike: the phone merges, the Mac's wins as today, and the phone
/// is told its formatting lost. The Mac, which didn't merge, is told
/// nothing. Applying the same again tells nothing more.
#[test]
fn formatting_that_loses_in_a_merge_is_said() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "shared\n\nend");
    settle(&[&mac, &phone]);
    let block = restyle(&mut phone, &n, 0, BlockKind::Heading { level: 2 });
    later();
    restyle(&mut mac, &n, 0, BlockKind::Quote);
    assert!(lost(&mac.sync()).is_empty());
    let r = phone.sync();
    assert_eq!(lost(&r), [(n.clone(), vec![(block, Lost::Format)], true, "Mac".to_string())]);
    assert!(!r.events.iter().any(|e| matches!(e, Event::Conflict { .. })), "no twin: {:?}", r.events);
    settle(&[&mac, &phone]);
    assert_same(&[&mac, &phone]);
    let kind = phone.lib().get(phone.id(&n).unwrap()).unwrap().blocks[0].kind.clone();
    assert_eq!(kind, BlockKind::Quote, "the later kept, as today");
    assert!(lost(&phone.sync()).is_empty(), "said once");
}

/// The same with the phone's change the later: the phone merges and
/// is told the Mac's lost (`ours_lost` false).
#[test]
fn formatting_of_theirs_that_loses_is_said_too() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "shared\n\nend");
    settle(&[&mac, &phone]);
    restyle(&mut mac, &n, 0, BlockKind::Quote);
    later();
    let block = restyle(&mut phone, &n, 0, BlockKind::Heading { level: 2 });
    mac.sync();
    assert_eq!(lost(&phone.sync()), [(n.clone(), vec![(block, Lost::Format)], false, "Mac".to_string())]);
}

/// 2: a block moved on both devices to different places: the later
/// place wins, as today, and the merging device is told.
#[test]
fn a_place_that_loses_in_a_merge_is_said() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "a\n\nb\n\nc\n\nd");
    settle(&[&mac, &phone]);
    let block = reorder(&mut phone, &n, 3, 0);
    later();
    reorder(&mut mac, &n, 3, 1);
    mac.sync();
    let r = phone.sync();
    assert_eq!(lost(&r), [(n.clone(), vec![(block, Lost::Place)], true, "Mac".to_string())]);
    settle(&[&mac, &phone]);
    assert_same(&[&mac, &phone]);
    assert_eq!(phone.texts(&n), ["a", "d", "b", "c"], "the later place, as today");
}

/// Moved on both to the same place: nothing lost, nothing said.
#[test]
fn the_same_move_on_both_says_nothing() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "a\n\nb\n\nc");
    settle(&[&mac, &phone]);
    reorder(&mut phone, &n, 2, 0);
    phone.edit_block(&n, 1, "a, phone");
    later();
    reorder(&mut mac, &n, 2, 0);
    mac.sync();
    assert!(lost(&phone.sync()).is_empty());
}

/// 3: real twins (other words) give `Conflict` as today, and no
/// `MergeLost`.
#[test]
fn other_words_give_a_twin_and_no_loss() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "shared\n\nend");
    settle(&[&mac, &phone]);
    phone.edit_block(&n, 0, "the phone's version");
    later();
    mac.edit_block(&n, 0, "the Mac's version");
    mac.sync();
    let r = phone.sync();
    assert!(r.events.iter().any(|e| matches!(e, Event::Conflict { .. })));
    assert!(lost(&r).is_empty());
}

/// Two blocks of one note lost in one merge: one event, both blocks.
#[test]
fn losses_in_one_note_are_one_event() {
    let hub = fake_hub(LIBRARY);
    let (mut mac, mut phone) = (Device::new(&hub, "Mac"), Device::new(&hub, "Phone"));
    let n = mac.create("SYNC TEST note", None, "one\n\ntwo\n\nend");
    settle(&[&mac, &phone]);
    let a = restyle(&mut phone, &n, 0, BlockKind::Heading { level: 2 });
    let b = restyle(&mut phone, &n, 1, BlockKind::Heading { level: 3 });
    later();
    restyle(&mut mac, &n, 0, BlockKind::Quote);
    restyle(&mut mac, &n, 1, BlockKind::Bullet);
    mac.sync();
    let got = lost(&phone.sync());
    assert_eq!(got.len(), 1, "{got:?}");
    let mut blocks = got[0].1.clone();
    blocks.sort_by_key(|x| x.0);
    let mut want = vec![(a, Lost::Format), (b, Lost::Format)];
    want.sort_by_key(|x| x.0);
    assert_eq!(blocks, want);
}
