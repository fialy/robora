//! Pictures through a fake hub: up after the notes, down when missing,
//! each checked by its hash; cut-off transfers, away from home, nothing
//! ever deleted.

mod common;

use common::*;
use learning_skills_hub::testing::{FakeFiles, TINY_PNG, fake_hub};
use learning_skills_store::assets::{self, sha256_hex};
use learning_skills_sync::{Event, FileOptions, TransportError, sync_files};

/// A real picture, different for each `n` (bytes after the PNG's end).
fn pic(n: u8) -> Vec<u8> {
    let mut b = TINY_PNG.to_vec();
    b.extend_from_slice(&[n; 8]);
    b
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="5" height="5"/></svg>"#;

fn devices() -> (FakeFiles, Device, Device) {
    let hub = fake_hub(LIBRARY);
    let files = FakeFiles::default();
    let phone = Device::on_disk(&hub, &files, "Phone");
    let other = Device::on_disk(&hub, &files, "Other phone");
    (files, phone, other)
}

fn status(d: &Device) -> (u32, u32) {
    assets::status(&d.conn).unwrap()
}

#[test]
fn a_picture_made_on_one_device_shows_on_the_other() {
    let (files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST pictures", None, "a photo:");
    let name = assets::add(&phone.conn, &pic(1), "png", Some("IMG_0001")).unwrap();
    phone.add_image(&n, &name);
    assert_eq!(status(&phone), (0, 1), "waiting to upload");
    let r = phone.sync();
    assert_eq!(r.files.pushed, 1);
    assert_eq!(files.lock().unwrap().get(&name), Some(&pic(1)));
    assert_eq!(status(&phone), (0, 0));
    // The other device: the note, then the file, checked.
    let r = other.sync();
    assert_eq!(r.files.ready, vec![name.clone()]);
    assert!(r.events.contains(&Event::AssetReady { name: name.clone() }));
    assert_eq!(std::fs::read(other.assets_dir().join(&name)).unwrap(), pic(1));
    let row = assets::get(&other.conn, &name).unwrap().unwrap();
    assert_eq!((row.have, row.pushed, row.sha256), (true, true, Some(sha256_hex(&pic(1)))));
    assert_eq!(status(&other), (0, 0));
    // Nothing more to do either way.
    let calls = *other.t.asset_calls.borrow();
    other.sync();
    phone.sync();
    assert_eq!(*other.t.asset_calls.borrow(), calls);
}

#[test]
fn an_upload_cut_off_halfway_is_refused_and_sent_again() {
    let (files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST cut", None, "");
    let name = assets::add(&phone.conn, &pic(2), "png", None).unwrap();
    phone.add_image(&n, &name);
    phone.t.faults.borrow_mut().cut_upload = true;
    let r = phone.sync();
    assert_eq!(r.files.pushed, 0);
    assert_eq!(r.files.failed.len(), 1, "{:?}", r.files.failed);
    assert!(files.lock().unwrap().is_empty(), "the hub kept nothing of it");
    assert_eq!(status(&phone), (0, 1), "still waiting to upload");
    // Meanwhile the other device has the note: the picture is on the way.
    let r = other.sync();
    assert!(r.files.ready.is_empty());
    assert_eq!(status(&other), (1, 0));
    assert!(!other.assets_dir().join(&name).exists());
    // Next round: whole.
    assert_eq!(phone.sync().files.pushed, 1);
    assert_eq!(files.lock().unwrap().get(&name), Some(&pic(2)));
    assert_eq!(other.sync().files.ready, vec![name.clone()]);
    assert_eq!(std::fs::read(other.assets_dir().join(&name)).unwrap(), pic(2));
}

#[test]
fn a_download_cut_off_halfway_is_not_kept() {
    let (_files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST cut down", None, "");
    let name = assets::add(&phone.conn, &pic(3), "png", None).unwrap();
    phone.add_image(&n, &name);
    phone.sync();
    other.t.faults.borrow_mut().cut_download = true;
    let r = other.sync();
    assert!(r.files.ready.is_empty());
    assert_eq!(r.files.failed.len(), 1);
    assert_eq!(status(&other), (1, 0));
    // No file under its name, and no half-written one left.
    assert_eq!(std::fs::read_dir(other.assets_dir()).map_or(0, |d| d.count()), 0);
    assert_eq!(other.sync().files.ready, vec![name.clone()]);
    assert_eq!(std::fs::read(other.assets_dir().join(&name)).unwrap(), pic(3));
}

/// Away from home: the photo and its note wait on the phone; at home the
/// note goes first, then the picture; the other device gets both.
#[test]
fn a_picture_added_away_from_home_goes_up_once_back() {
    let (files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST away", None, "before");
    phone.sync();
    other.sync();
    phone.t.faults.borrow_mut().offline = true;
    let name = assets::add(&phone.conn, &pic(4), "png", Some("away")).unwrap();
    phone.add_image(&n, &name);
    assert!(learning_skills_sync::sync_once(&phone.conn, &phone.t).is_err(), "offline");
    assert_eq!(status(&phone), (0, 1));
    assert!(phone.pending() > 0);
    // The file is safe on the phone meanwhile.
    assert_eq!(std::fs::read(phone.assets_dir().join(&name)).unwrap(), pic(4));
    // Home.
    phone.t.faults.borrow_mut().offline = false;
    let r = phone.sync();
    assert!(r.pushed > 0 && r.files.pushed == 1);
    assert_eq!(phone.pending(), 0);
    assert_eq!(status(&phone), (0, 0));
    assert!(files.lock().unwrap().contains_key(&name));
    let r = other.sync();
    assert_eq!(r.files.ready, vec![name.clone()]);
    assert_eq!(other.texts(&n).len(), 2);
}

/// The hub lost its answer mid-round (offline after the notes): the
/// pictures stop, the round still counts, and they go next time.
#[test]
fn going_offline_between_notes_and_pictures_keeps_the_notes() {
    let (_files, mut phone, _other) = devices();
    let n = phone.create("SYNC TEST between", None, "");
    let name = assets::add(&phone.conn, &pic(5), "png", None).unwrap();
    phone.add_image(&n, &name);
    learning_skills_sync::sync_notes(&phone.conn, &phone.t).unwrap();
    phone.t.faults.borrow_mut().offline = true;
    let r = sync_files(&phone.conn, &phone.t, &FileOptions::default()).unwrap();
    assert_eq!(r.stopped, Some(TransportError::Offline));
    assert_eq!(phone.pending(), 0);
    assert_eq!(status(&phone), (0, 1));
}

/// Off Wi-Fi: uploads go, downloads wait. The open note's pictures come
/// first, a few per round.
#[test]
fn downloads_wait_for_wifi_and_the_open_note_goes_first() {
    let (_files, mut phone, other) = devices();
    let a = phone.create("SYNC TEST many", None, "");
    let b = phone.create("SYNC TEST open", None, "");
    let mut names = Vec::new();
    for i in 0..5 {
        let name = assets::add(&phone.conn, &pic(10 + i), "png", None).unwrap();
        phone.add_image(&a, &name);
        names.push(name);
    }
    let open = assets::add(&phone.conn, &pic(20), "png", None).unwrap();
    phone.add_image(&b, &open);
    phone.sync();
    learning_skills_sync::sync_notes(&other.conn, &other.t).unwrap();
    assert_eq!(status(&other), (6, 0));
    let cell = FileOptions { pull: false, ..FileOptions::default() };
    assert!(sync_files(&other.conn, &other.t, &cell).unwrap().ready.is_empty());
    let wifi = FileOptions { first: vec![open.clone()], max_requests: 2, ..FileOptions::default() };
    let r = sync_files(&other.conn, &other.t, &wifi).unwrap();
    assert_eq!(r.ready, vec![open.clone(), names[0].clone()]);
    let r = sync_files(&other.conn, &other.t, &FileOptions::default()).unwrap();
    assert_eq!(r.ready, names[1..].to_vec());
    assert_eq!(status(&other), (0, 0));
}

/// A note naming a picture the hub hasn't got (yet): on the way, the
/// others aren't held up, and it comes once it's there.
#[test]
fn a_picture_the_hub_hasnt_got_waits_at_the_back() {
    let (files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST missing", None, "");
    phone.add_image(&n, "0badf00d-nowhere.png");
    let here = assets::add(&phone.conn, &pic(6), "png", None).unwrap();
    phone.add_image(&n, &here);
    phone.sync();
    // The phone hasn't got it either.
    assert_eq!(status(&phone), (1, 0));
    let r = other.sync();
    assert_eq!(r.files.ready, vec![here.clone()]);
    assert_eq!(status(&other), (1, 0));
    // It turns up on the hub (from the Mac, say).
    files.lock().unwrap().insert("0badf00d-nowhere.png".into(), pic(7));
    assert_eq!(other.sync().files.ready, vec!["0badf00d-nowhere.png".to_string()]);
    assert_eq!(phone.sync().files.ready, vec!["0badf00d-nowhere.png".to_string()]);
}

/// An SVG comes down as is and drawn as a PNG next to it.
#[test]
fn an_svg_comes_with_its_drawing() {
    let (files, mut phone, other) = devices();
    let n = phone.create("SYNC TEST svg", None, "");
    files.lock().unwrap().insert("1b2c3d4e5f60.svg".into(), SVG.as_bytes().to_vec());
    phone.add_image(&n, "1b2c3d4e5f60.svg");
    phone.sync();
    assert_eq!(std::fs::read(phone.assets_dir().join("1b2c3d4e5f60.svg")).unwrap(), SVG.as_bytes());
    assert_eq!(std::fs::read(phone.assets_dir().join("1b2c3d4e5f60.svg.png")).unwrap(), TINY_PNG);
    assert_eq!(other.sync().files.ready, vec!["1b2c3d4e5f60.svg".to_string()]);
    let row = assets::get(&phone.conn, "1b2c3d4e5f60.svg").unwrap().unwrap();
    assert_eq!(row.sha256, Some(sha256_hex(SVG.as_bytes())), "the SVG's hash, not the drawing's");
}

/// Sync never deletes or replaces a picture: not when its block goes,
/// not when the hub has other bytes under the name.
#[test]
fn sync_never_deletes_or_replaces_a_picture() {
    let (files, mut phone, mut other) = devices();
    let n = phone.create("SYNC TEST keep", None, "");
    let name = assets::add(&phone.conn, &pic(8), "png", None).unwrap();
    phone.add_image(&n, &name);
    phone.sync();
    other.sync();
    // The block removed, the note deleted: the files stay everywhere.
    other.remove_block(&n, 0);
    other.delete(&n);
    other.sync();
    phone.sync();
    assert!(phone.assets_dir().join(&name).exists() && other.assets_dir().join(&name).exists());
    assert!(files.lock().unwrap().contains_key(&name));
    // A file already here under a name the hub has other bytes for: kept.
    let third = Device::on_disk(&phone.t.hub, &files, "Third");
    std::fs::create_dir_all(third.assets_dir()).unwrap();
    std::fs::write(third.assets_dir().join(&name), pic(9)).unwrap();
    let again = phone.create("SYNC TEST keep 2", None, "");
    phone.add_image(&again, &name);
    phone.sync();
    third.sync();
    assert!(assets::get(&third.conn, &name).unwrap().is_some_and(|a| a.have));
    assert_eq!(std::fs::read(third.assets_dir().join(&name)).unwrap(), pic(9));
}

/// An SVG this phone wrote itself (a pack's import): it goes up, and on
/// Wi-Fi its drawing comes down after it, since the phone shows an SVG as
/// the PNG the hub draws. Before, only a picture the phone hadn't got
/// was drawn, so this one showed empty. A second round asks for nothing;
/// a drawing already here is kept.
#[test]
fn an_svg_made_here_gets_its_drawing_once() {
    let (files, mut phone, _other) = devices();
    let n = phone.create("SYNC TEST svg here", None, "");
    let name = "9f8e7d6c5b4a.svg";
    std::fs::create_dir_all(phone.assets_dir()).unwrap();
    std::fs::write(phone.assets_dir().join(name), SVG).unwrap();
    assets::record_added(&phone.conn, name).unwrap();
    phone.add_image(&n, name);
    let png = phone.assets_dir().join(format!("{name}.png"));

    // Away from Wi-Fi: it goes up, nothing comes down.
    learning_skills_sync::sync_notes(&phone.conn, &phone.t).unwrap();
    let cell = FileOptions { pull: false, ..FileOptions::default() };
    assert_eq!(sync_files(&phone.conn, &phone.t, &cell).unwrap().pushed, 1);
    assert_eq!(files.lock().unwrap().get(name).map(Vec::as_slice), Some(SVG.as_bytes()));
    assert!(!png.exists());

    // On Wi-Fi: the drawing.
    let r = sync_files(&phone.conn, &phone.t, &FileOptions::default()).unwrap();
    assert_eq!((r.failed.clone(), r.stopped.clone()), (vec![], None));
    assert_eq!(std::fs::read(&png).unwrap(), TINY_PNG);
    assert_eq!(std::fs::read(phone.assets_dir().join(name)).unwrap(), SVG.as_bytes(), "the SVG untouched");
    assert_eq!(status(&phone), (0, 0));

    // Again: no request at all.
    let calls = *phone.t.asset_calls.borrow();
    sync_files(&phone.conn, &phone.t, &FileOptions::default()).unwrap();
    assert_eq!(*phone.t.asset_calls.borrow(), calls);

    // A drawing that's already here is never replaced.
    let other = "1a2b3c4d5e6f.svg";
    std::fs::write(phone.assets_dir().join(other), SVG).unwrap();
    std::fs::write(phone.assets_dir().join(format!("{other}.png")), b"mine").unwrap();
    assets::record_added(&phone.conn, other).unwrap();
    phone.add_image(&n, other);
    phone.sync();
    assert_eq!(std::fs::read(phone.assets_dir().join(format!("{other}.png"))).unwrap(), b"mine");
}

/// The hub, but refusing some uploads for good (a format it won't take,
/// say), as `Permanent`.
struct Refusing<'a> {
    inner: &'a learning_skills_hub::testing::FakeTransport,
    refuse: std::collections::HashSet<String>,
}

impl learning_skills_sync::Transport for Refusing<'_> {
    fn push(&self, c: &[learning_skills_sync::Change]) -> Result<learning_skills_sync::PushResult, TransportError> {
        self.inner.push(c)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, TransportError> {
        self.inner.pull(after, limit)
    }
    fn put_asset(&self, name: &str, bytes: &[u8], sha256: &str) -> Result<(), TransportError> {
        if self.refuse.contains(name) {
            return Err(TransportError::Permanent("this hub doesn't take that picture".into()));
        }
        self.inner.put_asset(name, bytes, sha256)
    }
    fn get_asset(&self, name: &str, w: Option<u32>) -> Result<Option<learning_skills_sync::Fetched>, TransportError> {
        self.inner.get_asset(name, w)
    }
}

/// Pictures the hub refuses for good go to the back of the queue, as
/// downloads do (EDGE-CASES.md, 2026-12-20): a round's whole budget of
/// them can't keep a good picture from going up, or the downloads from
/// coming down, round after round.
#[test]
fn pictures_the_hub_refuses_dont_hold_up_the_others() {
    let (_files, mut phone, mut other) = devices();
    // On the other device: one to come down to the phone.
    let theirs_note = other.create("SYNC TEST theirs", None, "");
    let theirs = assets::add(&other.conn, &pic(200), "png", None).unwrap();
    other.add_image(&theirs_note, &theirs);
    other.sync();
    // On the phone: a whole round's budget the hub refuses, then a good one.
    let n = phone.create("SYNC TEST refused", None, "");
    let budget = FileOptions::default().max_requests;
    let mut refuse = std::collections::HashSet::new();
    for i in 0..budget {
        let name = assets::add(&phone.conn, &pic(i as u8), "png", None).unwrap();
        phone.add_image(&n, &name);
        refuse.insert(name);
    }
    let good = assets::add(&phone.conn, &pic(150), "png", None).unwrap();
    phone.add_image(&n, &good);
    // Made one after another, as in real use (not all in one second).
    for (i, name) in refuse.iter().chain([&good]).enumerate() {
        let at = if *name == good { 2_000 } else { 1_000 + i as i64 };
        phone.conn.execute("UPDATE assets SET created_at = ? WHERE name = ?", rusqlite::params![at, name]).unwrap();
    }
    // Every column of every refused picture's row (`*`: all there are,
    // not the hidden rowid), to compare after.
    let rows = |conn: &rusqlite::Connection| -> Vec<Vec<String>> {
        let mut st = conn.prepare("SELECT * FROM assets ORDER BY name").unwrap();
        let n = st.column_count();
        st.query_map([], |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i).map(|v| format!("{v:?}"))).collect()).unwrap().map(Result::unwrap).collect()
    };
    let refused_rows = |conn: &rusqlite::Connection, refuse: &std::collections::HashSet<String>| -> Vec<Vec<String>> {
        rows(conn).into_iter().filter(|r| refuse.iter().any(|n| r[0] == format!("Text({n:?})"))).collect()
    };
    let before = refused_rows(&phone.conn, &refuse);
    assert_eq!(before.len(), budget);
    let rowids = |conn: &rusqlite::Connection| -> Vec<i64> { conn.prepare("SELECT rowid FROM assets ORDER BY name").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
    let rowids_before = rowids(&phone.conn);
    let hub = Refusing { inner: &phone.t, refuse: refuse.clone() };

    let mut pushed = 0;
    let mut ready = vec![];
    for _ in 0..3 {
        let r = learning_skills_sync::sync_once(&phone.conn, &hub).unwrap();
        pushed += r.files.pushed;
        ready.extend(r.files.ready);
    }
    assert_eq!(pushed, 1, "the good one went up");
    assert!(_files.lock().unwrap().contains_key(&good));
    assert!(ready.contains(&theirs), "and the other device's came down");
    // The refused ones still wait, named, for a hub that takes them.
    assert_eq!(status(&phone).1 as usize, budget);
    // Moved to the back: only their place changed, every column the same.
    assert_eq!(refused_rows(&phone.conn, &refuse), before, "nothing about a refused picture changed but its place");
    assert_ne!(rowids(&phone.conn), rowids_before, "they did move");
}
