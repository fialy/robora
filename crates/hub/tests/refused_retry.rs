//! A picture the hub refuses for what it is (not a picture, too big) is
//! tried three times per version of its bytes, then left alone on this
//! device; the round goes on, and the notice comes once.

mod common;

use common::*;
use learning_skills_hub::testing::{FakeTransport, TINY_PNG, fake_hub};
use learning_skills_store::assets;
use learning_skills_sync::files::{PictureProblem, REFUSED_NOT_A_PICTURE};
use learning_skills_sync::{Transport, TransportError};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

fn pic(n: u8) -> Vec<u8> {
    let mut b = TINY_PNG.to_vec();
    b.extend_from_slice(&[n; 8]);
    b
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// `refuse` is refused as not a picture; the rest go up.
    Refuse,
    /// Every upload: the hub can't be reached.
    Offline,
    /// Every upload: 503, retry later.
    Busy,
    /// `refuse` is refused as too big.
    TooBig,
}

/// The fake hub, refusing one name, counting each name's uploads.
struct Hub<'a> {
    inner: &'a FakeTransport,
    refuse: RefCell<String>,
    mode: Cell<Mode>,
    puts: RefCell<HashMap<String, usize>>,
}

impl Transport for Hub<'_> {
    fn push(&self, c: &[learning_skills_sync::Change]) -> Result<learning_skills_sync::PushResult, TransportError> {
        self.inner.push(c)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        *self.puts.borrow_mut().entry(name.to_string()).or_default() += 1;
        match self.mode.get() {
            Mode::Offline => return Err(TransportError::Offline),
            Mode::Busy => return Err(TransportError::RetryLater(None)),
            Mode::Refuse if *self.refuse.borrow() == name => return Err(TransportError::Permanent(REFUSED_NOT_A_PICTURE.into())),
            Mode::TooBig if *self.refuse.borrow() == name => return Err(TransportError::TooBig("at most 10 bytes".into())),
            _ => {}
        }
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, w: Option<u32>) -> Result<Option<learning_skills_sync::Fetched>, TransportError> {
        self.inner.get_asset(name, w)
    }
}

fn hub_for<'a>(d: &'a Device, refuse: &str, mode: Mode) -> Hub<'a> {
    Hub { inner: &d.t, refuse: RefCell::new(refuse.into()), mode: Cell::new(mode), puts: RefCell::default() }
}

fn phone() -> Device {
    Device::on_disk(&fake_hub(LIBRARY), &Default::default(), "Phone")
}

/// A picture in a note on `d`.
fn add(d: &mut Device, n: u8) -> String {
    let note = d.create(&format!("SYNC TEST refused {n}"), None, "");
    let name = assets::add(&d.conn, &pic(n), "png", None).unwrap();
    d.add_image(&note, &name);
    name
}

fn round(d: &Device, h: &Hub) -> learning_skills_sync::SyncReport {
    learning_skills_sync::sync_once(&d.conn, h).unwrap()
}

fn failed_names(r: &learning_skills_sync::SyncReport) -> Vec<String> {
    r.files.failed.iter().map(|(n, _)| n.clone()).collect()
}

#[test]
fn a_file_refused_three_times_isnt_sent_a_fourth_and_the_rest_go_on() {
    let mut phone = phone();
    let bad = add(&mut phone, 1);
    let h = hub_for(&phone, &bad, Mode::Refuse);
    let mut good = vec![];
    for i in 0..6 {
        // A new good picture each round, made after the refused one.
        good.push(assets::add(&phone.conn, &pic(10 + i), "png", None).unwrap());
        let r = round(&phone, &h);
        assert_eq!(r.files.uploaded, vec![good.last().unwrap().clone()], "round {i}");
    }
    assert_eq!(h.puts.borrow()[&bad], 3, "tried three times, then left alone");
    // Still here, still in its note, still waiting for a hub that takes it.
    assert!(phone.assets_dir().join(&bad).is_file());
    assert_eq!(assets::get(&phone.conn, &bad).unwrap().map(|a| (a.have, a.pushed)), Some((true, false)));
}

#[test]
fn the_same_file_with_new_bytes_is_sent_again() {
    let mut phone = phone();
    let bad = add(&mut phone, 1);
    let h = hub_for(&phone, &bad, Mode::Refuse);
    for _ in 0..4 {
        round(&phone, &h);
    }
    assert_eq!(h.puts.borrow()[&bad], 3);
    // Its bytes change: tried again from zero, three more times.
    std::fs::write(phone.assets_dir().join(&bad), pic(2)).unwrap();
    for _ in 0..5 {
        round(&phone, &h);
    }
    assert_eq!(h.puts.borrow()[&bad], 6);
}

#[test]
fn an_offline_round_or_a_503_isnt_a_refusal() {
    let mut phone = phone();
    let bad = add(&mut phone, 1);
    let h = hub_for(&phone, &bad, Mode::Refuse);
    round(&phone, &h);
    for mode in [Mode::Offline, Mode::Busy, Mode::Offline, Mode::Busy] {
        h.mode.set(mode);
        let r = round(&phone, &h);
        assert!(r.files.stopped.is_some(), "the pictures stopped: {:?}", r.files);
    }
    // Two more refusals still to go: the offline and busy rounds didn't count.
    h.mode.set(Mode::Refuse);
    for _ in 0..4 {
        round(&phone, &h);
    }
    assert_eq!(h.puts.borrow()[&bad], 1 + 4 + 2);
}

#[test]
fn the_notice_comes_once_not_every_round() {
    for mode in [Mode::Refuse, Mode::TooBig] {
        let mut phone = phone();
        let bad = add(&mut phone, 1);
        let h = hub_for(&phone, &bad, mode);
        let mut notices = vec![];
        for _ in 0..6 {
            let r = round(&phone, &h);
            notices.extend(failed_names(&r).into_iter().zip(r.files.failed.iter().map(|(_, p)| p.clone())));
        }
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert_eq!(notices[0].0, bad);
        match (mode, &notices[0].1) {
            (Mode::Refuse, PictureProblem::NotAPicture) | (Mode::TooBig, PictureProblem::TooBig { .. }) => {}
            (_, p) => panic!("{p:?}"),
        }
    }
}

/// A file replaced on disk before it went up (the same name, other
/// bytes): it goes up as it is now, with that hash, and its record says
/// so; not refused as "cut off?" round after round.
#[test]
fn a_replaced_file_goes_up_with_its_new_bytes() {
    let hub = fake_hub(LIBRARY);
    let files = learning_skills_hub::testing::FakeFiles::default();
    let mut phone = Device::on_disk(&hub, &files, "Phone");
    let name = add(&mut phone, 1);
    std::fs::write(phone.assets_dir().join(&name), pic(2)).unwrap();
    let r = phone.sync();
    assert_eq!(r.files.uploaded, vec![name.clone()], "{:?}", r.files);
    assert_eq!(files.lock().unwrap().get(&name), Some(&pic(2)), "the hub has the file as it is now");
    let row = assets::get(&phone.conn, &name).unwrap().unwrap();
    assert_eq!((row.sha256, row.size, row.pushed), (Some(assets::sha256_hex(&pic(2))), Some(pic(2).len() as i64), true));
    // Nothing more to send.
    let calls = *phone.t.asset_calls.borrow();
    phone.sync();
    assert_eq!(*phone.t.asset_calls.borrow(), calls);
}

/// A file damaged on disk (half written, say), not the bytes recorded
/// when it was added: never sent, so the damage doesn't reach the other
/// devices. Said once, checked three times, then left alone; its record
/// unchanged.
#[test]
fn a_damaged_file_isnt_sent_and_is_said_once() {
    let mut phone = phone();
    let name = add(&mut phone, 1);
    let before = assets::get(&phone.conn, &name).unwrap().unwrap();
    let cut = &pic(1)[..TINY_PNG.len() / 2];
    std::fs::write(phone.assets_dir().join(&name), cut).unwrap();
    let h = hub_for(&phone, "nothing", Mode::Refuse);
    let mut said = vec![];
    for _ in 0..6 {
        let r = round(&phone, &h);
        said.extend(r.files.failed);
    }
    assert_eq!(h.puts.borrow().get(&name), None, "never sent");
    assert_eq!(said, vec![(name.clone(), PictureProblem::Damaged)]);
    assert_eq!(assets::refusals(&phone.conn, &name, &assets::sha256_hex(cut)).unwrap(), 3, "checked three times");
    let after = assets::get(&phone.conn, &name).unwrap().unwrap();
    assert_eq!((after.sha256, after.size, after.have, after.pushed), (before.sha256, before.size, true, false), "the record is unchanged");
    assert!(phone.assets_dir().join(&name).is_file(), "and the file is kept");
}
