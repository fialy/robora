//! A chat's title that loses to another device's by clock
//! (`docs/tasks/losses-said.md` part 4): the later title still wins, as
//! before, and the device that can tell says so
//! (`Event::ChatTitleDropped`), by the rule note titles use: theirs came
//! in older than ours made here (ours kept), or theirs is later and the
//! hub took ours in this same round (theirs kept). Nothing stored or sent
//! changes.

mod common;

use common::*;
use learning_skills_store::change::Change;
use learning_skills_store::chat::{self, ChatLine, Sending};
use learning_skills_sync::{Event, PullResult, PushResult, SyncReport, Transport, TransportError, sync_once};

/// The device's fake transport to a hub that says `"chats": 1`.
struct ReadsChats<'a>(&'a learning_skills_hub::testing::FakeTransport);

impl Transport for ReadsChats<'_> {
    fn reads_chats(&self) -> Result<bool, TransportError> {
        Ok(true)
    }
    fn push(&self, changes: &[Change]) -> Result<PushResult, TransportError> {
        self.0.push(changes)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<PullResult, TransportError> {
        self.0.pull(after, limit)
    }
}

fn round(d: &Device) -> SyncReport {
    sync_once(&d.conn, &ReadsChats(&d.t)).unwrap()
}

fn settle(ds: &[&Device]) {
    for _ in 0..6 {
        for d in ds {
            round(d);
        }
    }
}

fn converted(hub: &learning_skills_hub::SharedHub, name: &str) -> Device {
    let d = Device::new(hub, name);
    chat::migrate_chat_sync(&d.conn).unwrap();
    d
}

const DONE: Sending = Sending { open_from: None, providers: &[] };

/// The chat notices in a round: (kept, dropped, device).
fn dropped(r: &SyncReport) -> Vec<(String, String, String)> {
    r.events
        .iter()
        .filter_map(|e| match e {
            Event::ChatTitleDropped { kept, dropped, device, .. } => Some((kept.clone(), dropped.clone(), device.clone())),
            _ => None,
        })
        .collect()
}

fn later() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

/// A chat made on the Mac and on the phone too: (its id on the Mac, on
/// the phone).
fn shared_chat(mac: &mut Device, phone: &Device) -> (i64, i64) {
    let with = vec![(None, ChatLine::new("user", "SYNC TEST q"))];
    let (id, _) = chat::save_and_send_chat_in(&mut mac.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[mac, phone]);
    let on_phone = chat::list_chats_in(&phone.conn).unwrap()[0].id;
    (id, on_phone)
}

fn title(d: &Device) -> String {
    chat::list_chats_in(&d.conn).unwrap()[0].title.clone()
}

/// Both rename the chat, the phone's later. The Mac, pushing its own in
/// the round the phone's came in, says its name lost; the phone, getting
/// the Mac's earlier one, says its own was kept. Both end with the later
/// name, and a round after says nothing.
#[test]
fn both_rename_a_chat_and_each_side_says_what_lost() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, on_phone) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    later();
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST shrubs").unwrap();
    assert!(dropped(&round(&phone)).is_empty(), "nothing came in yet");
    let at_mac = dropped(&round(&mac));
    assert_eq!(at_mac, [("SYNC TEST shrubs".into(), "SYNC TEST trees".into(), "iPhone".into())], "ours lost, said");
    let at_phone = dropped(&round(&phone));
    assert_eq!(at_phone, [("SYNC TEST shrubs".into(), "SYNC TEST trees".into(), "Mac".into())], "ours kept, said");
    assert_eq!((title(&mac), title(&phone)), ("SYNC TEST shrubs".into(), "SYNC TEST shrubs".into()));
    assert!(dropped(&round(&mac)).is_empty() && dropped(&round(&phone)).is_empty(), "said once");
}

/// A rename on one device only: the other takes it and says nothing.
#[test]
fn a_rename_on_one_device_says_nothing() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, _) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    assert!(dropped(&round(&mac)).is_empty());
    assert!(dropped(&round(&phone)).is_empty());
    assert_eq!(title(&phone), "SYNC TEST trees");
}

/// The same name on both: nothing lost, nothing said.
#[test]
fn the_same_name_on_both_says_nothing() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, on_phone) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    later();
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST trees").unwrap();
    for d in [&phone, &mac, &phone, &mac] {
        assert!(dropped(&round(d)).is_empty(), "on {}", d.name);
    }
}

/// The known limit, as for note titles: ours went out in an earlier
/// round, and a later name made without seeing it comes in a round after.
/// It wins by clock, as always; the Mac can't tell it from a rename made
/// after seeing ours, so it says nothing there (the phone, getting ours
/// as the earlier one, does).
#[test]
fn a_later_name_made_without_seeing_ours_in_a_later_round_says_nothing_here() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, on_phone) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    assert!(dropped(&round(&mac)).is_empty(), "ours goes out in round 1");
    later();
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST shrubs").unwrap();
    assert_eq!(dropped(&round(&phone)), [("SYNC TEST shrubs".into(), "SYNC TEST trees".into(), "Mac".into())], "the phone can tell");
    assert!(dropped(&round(&mac)).is_empty(), "the limit: the Mac can't");
    assert_eq!(title(&mac), "SYNC TEST shrubs");
}

/// The same changes pulled twice (from before them again): said once.
#[test]
fn the_same_batch_twice_says_it_once() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, on_phone) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    later();
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST shrubs").unwrap();
    round(&phone);
    round(&mac);
    assert_eq!(dropped(&round(&phone)).len(), 1);
    learning_skills_store::write_meta_in(&phone.conn, learning_skills_store::log::META_CURSOR, "0").unwrap();
    assert!(dropped(&round(&phone)).is_empty(), "pulled again: nothing new");
}

/// Two names from the other device in one batch, both older than ours:
/// one notice for the chat, naming the last of them to come in.
#[test]
fn two_names_in_one_batch_say_it_once_with_the_last() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone) = (converted(&hub, "Mac"), converted(&hub, "iPhone"));
    let (on_mac, on_phone) = shared_chat(&mut mac, &phone);
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST shrubs").unwrap();
    later();
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST bushes").unwrap();
    later();
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    round(&phone);
    assert_eq!(dropped(&round(&mac)), [("SYNC TEST trees".into(), "SYNC TEST bushes".into(), "iPhone".into())]);
    assert_eq!(title(&mac), "SYNC TEST trees");
}

/// Two devices' names lose to the Mac's in one batch: each is said, once,
/// with its own device (sync rule: nothing is dropped silently). A
/// device's own earlier name, replaced by that device, isn't a loss (the
/// test above).
#[test]
fn two_devices_names_in_one_batch_are_each_said() {
    let hub = learning_skills_hub::testing::fake_hub(LIBRARY);
    let (mut mac, phone, pad) = (converted(&hub, "Mac"), converted(&hub, "iPhone"), converted(&hub, "iPad"));
    let with = vec![(None, ChatLine::new("user", "SYNC TEST q"))];
    let (on_mac, _) = chat::save_and_send_chat_in(&mut mac.conn, None, "SYNC TEST chat", &with, &[], 1, &DONE).unwrap();
    settle(&[&mac, &phone, &pad]);
    let (on_phone, on_pad) = (chat::list_chats_in(&phone.conn).unwrap()[0].id, chat::list_chats_in(&pad.conn).unwrap()[0].id);
    chat::rename_chat_in(&phone.conn, on_phone, "SYNC TEST shrubs").unwrap();
    later();
    chat::rename_chat_in(&pad.conn, on_pad, "SYNC TEST bushes").unwrap();
    later();
    chat::rename_chat_in(&mac.conn, on_mac, "SYNC TEST trees").unwrap();
    round(&phone);
    round(&pad);
    assert_eq!(
        dropped(&round(&mac)),
        [("SYNC TEST trees".into(), "SYNC TEST shrubs".into(), "iPhone".into()), ("SYNC TEST trees".into(), "SYNC TEST bushes".into(), "iPad".into())]
    );
    assert_eq!(title(&mac), "SYNC TEST trees");
}
