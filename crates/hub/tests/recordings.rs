//! Recordings through a fake hub, as pictures go (the owner, 2026-12-22):
//! up after the notes, down when missing, into `audio/`; never to a hub
//! that doesn't take them; a long one only on Wi-Fi.

mod common;

use common::*;
use learning_skills_core::{Block, BlockId, BlockKind};
use learning_skills_hub::testing::{FakeFiles, TINY_PNG, fake_hub};
use learning_skills_store::assets;
use learning_skills_sync::{FileOptions, sync_files};

/// A real recording (`crates/store/src/testdata/tiny.m4a`), different for
/// each `n`, `pad` bytes longer: a `free` box after its `mdat`.
fn recording(n: u8, pad: usize) -> Vec<u8> {
    let mut b = include_bytes!("../../store/src/testdata/tiny.m4a").to_vec();
    b.extend_from_slice(&((pad + 9) as u32).to_be_bytes());
    b.extend_from_slice(b"free");
    b.push(n);
    b.resize(b.len() + pad, 0);
    b
}

fn devices() -> (FakeFiles, Device, Device) {
    let hub = fake_hub(LIBRARY);
    let files = FakeFiles::default();
    (files.clone(), Device::on_disk(&hub, &files, "Phone"), Device::on_disk(&hub, &files, "Mac"))
}

/// A recording made on `d`: its file in `audio/`, its block in note `uid`,
/// waiting to go up.
fn record(d: &mut Device, uid: &str, name: &str, bytes: &[u8]) {
    let audio = d.dir.clone().unwrap().join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    std::fs::write(audio.join(name), bytes).unwrap();
    // Before its note is saved, as `record_added` says.
    assets::record_added(&d.conn, name).unwrap();
    let mut lib = d.lib();
    let id = d.id(uid).unwrap();
    let b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Audio { src: name.into(), duration_s: 1. });
    lib.get_mut(id).unwrap().blocks.push(b);
    lib.mark_dirty(id);
    d.save(lib);
}

fn audio_file(d: &Device, name: &str) -> Option<Vec<u8>> {
    std::fs::read(d.dir.clone().unwrap().join("audio").join(name)).ok()
}

/// A hub that takes recordings (its hello says so), on Wi-Fi or not.
fn takes(wifi: bool) -> FileOptions {
    FileOptions { recordings: true, pull: wifi, ..FileOptions::default() }
}

#[test]
fn a_recording_made_on_one_device_plays_on_the_other() {
    let (files, mut phone, mac) = devices();
    let n = phone.create("SYNC TEST recordings", None, "the lecture:");
    let bytes = recording(1, 0);
    record(&mut phone, &n, "lecture.m4a", &bytes);
    phone.sync();
    let r = sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    assert_eq!(r.uploaded, ["lecture.m4a"], "{r:?}");
    assert_eq!(files.lock().unwrap().get("lecture.m4a"), Some(&bytes));
    mac.sync();
    let r = sync_files(&mac.conn, &mac.t, &takes(true)).unwrap();
    assert_eq!(r.ready, ["lecture.m4a"], "{r:?}");
    assert_eq!(audio_file(&mac, "lecture.m4a"), Some(bytes), "in audio/, not assets/");
    assert!(!mac.dir.clone().unwrap().join("assets/lecture.m4a").exists());
}

/// A hub that doesn't say it takes recordings (an older one) is never sent
/// one and never asked for one; nothing is counted as failed, the
/// recording waits, and pictures go as before.
#[test]
fn a_hub_that_doesnt_take_recordings_is_never_sent_or_asked_one() {
    let (files, mut phone, mac) = devices();
    let n = phone.create("SYNC TEST older hub", None, "both:");
    record(&mut phone, &n, "talk.m4a", &recording(2, 0));
    let pic = assets::add(&phone.conn, TINY_PNG, "png", Some("IMG_1")).unwrap();
    phone.add_image(&n, &pic);
    // A round's files go with the default options: an older hub's.
    let older = FileOptions::default();
    assert!(!older.recordings, "off unless the hub says so");
    phone.sync();
    assert!(files.lock().unwrap().contains_key(&pic) && !files.lock().unwrap().contains_key("talk.m4a"));
    let r = sync_files(&phone.conn, &phone.t, &older).unwrap();
    assert_eq!((r.uploaded.clone(), r.failed.clone()), (vec![], vec![]), "{r:?}");
    assert!(!files.lock().unwrap().contains_key("talk.m4a"));
    assert!(assets::to_push(&phone.conn).unwrap().iter().any(|a| a.name == "talk.m4a"), "it waits");
    // The other side, its hub taking them now: it goes, and comes down
    // only where recordings are taken.
    sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    mac.sync();
    assert!(mac.dir.clone().unwrap().join("assets").join(&pic).is_file(), "the picture came down");
    let r = sync_files(&mac.conn, &mac.t, &older).unwrap();
    assert_eq!((r.ready.clone(), r.failed.clone()), (vec![], vec![]), "{r:?}");
    assert_eq!(audio_file(&mac, "talk.m4a"), None);
    let r = sync_files(&mac.conn, &mac.t, &takes(true)).unwrap();
    assert_eq!(r.ready, ["talk.m4a"]);
}

/// A recording over 20 MiB goes only on Wi-Fi; a short one goes on mobile
/// data too. Waiting isn't failing.
#[test]
fn a_long_recording_waits_for_wifi() {
    let (files, mut phone, _mac) = devices();
    let n = phone.create("SYNC TEST long", None, "two:");
    let long = recording(3, assets::WIFI_ONLY_OVER as usize);
    record(&mut phone, &n, "long.m4a", &long);
    record(&mut phone, &n, "short.m4a", &recording(4, 0));
    phone.sync();
    let r = sync_files(&phone.conn, &phone.t, &takes(false)).unwrap();
    assert_eq!((r.uploaded.clone(), r.failed.clone()), (vec!["short.m4a".to_string()], vec![]), "{r:?}");
    assert!(!files.lock().unwrap().contains_key("long.m4a"));
    let r = sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    assert_eq!(r.uploaded, ["long.m4a"]);
    assert_eq!(files.lock().unwrap().get("long.m4a").map(Vec::len), Some(long.len()));
}

/// A hub's recording that isn't one (or came cut) isn't kept here.
#[test]
fn a_bad_recording_from_the_hub_isnt_kept() {
    let (files, mut phone, mac) = devices();
    let n = phone.create("SYNC TEST bad", None, "this:");
    record(&mut phone, &n, "bad.m4a", &recording(5, 0));
    phone.sync();
    mac.sync();
    files.lock().unwrap().insert("bad.m4a".into(), TINY_PNG.to_vec());
    let r = sync_files(&mac.conn, &mac.t, &takes(true)).unwrap();
    assert_eq!(r.failed.len(), 1, "{r:?}");
    assert_eq!(audio_file(&mac, "bad.m4a"), None);
}

/// A hub whose download of a recording finds, half way, that another file
/// came under its name here (another round, a copy): a stand-in for that
/// moment, with `other` written there.
struct Arrives<'a> {
    inner: &'a learning_skills_hub::testing::FakeTransport,
    there: std::path::PathBuf,
    other: Vec<u8>,
}

impl learning_skills_sync::Transport for Arrives<'_> {
    fn push(&self, c: &[learning_skills_sync::Change]) -> Result<learning_skills_sync::PushResult, learning_skills_sync::TransportError> {
        self.inner.push(c)
    }
    fn pull(&self, after: Option<u64>, limit: usize) -> Result<learning_skills_sync::PullResult, learning_skills_sync::TransportError> {
        self.inner.pull(after, limit)
    }
    fn get_asset(&self, name: &str, w: Option<u32>) -> Result<Option<learning_skills_sync::Fetched>, learning_skills_sync::TransportError> {
        self.inner.get_asset(name, w)
    }
    fn get_into(&self, name: &str, out: &mut dyn std::io::Write, max: u64) -> Result<Option<String>, learning_skills_sync::TransportError> {
        std::fs::write(&self.there, &self.other).unwrap();
        self.inner.get_into(name, out, max)
    }
}

/// A file that came under a recording's name while it downloaded is
/// never replaced, and other bytes are never taken for the recording.
#[test]
fn a_recording_never_replaces_a_file_that_came_meanwhile() {
    let (_files, mut phone, mac) = devices();
    let n = phone.create("SYNC TEST meanwhile", None, "this:");
    let bytes = recording(6, 0);
    record(&mut phone, &n, "race.m4a", &bytes);
    phone.sync();
    sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    mac.sync();
    let there = mac.dir.clone().unwrap().join("audio/race.m4a");
    let other = recording(7, 0);
    let t = Arrives { inner: &mac.t, there: there.clone(), other: other.clone() };
    let r = sync_files(&mac.conn, &t, &takes(true)).unwrap();
    assert_eq!((r.ready.len(), r.failed.len()), (0, 1), "{r:?}");
    assert_eq!(std::fs::read(&there).unwrap(), other, "left as it came");
    assert!(!assets::get(&mac.conn, "race.m4a").unwrap().unwrap().have, "not taken for the recording");
    assert_eq!(downloads_left(&mac), 0);
    // The same bytes coming meanwhile are fine: it's the recording.
    std::fs::remove_file(&there).unwrap();
    let t = Arrives { inner: &mac.t, there: there.clone(), other: bytes.clone() };
    let r = sync_files(&mac.conn, &t, &takes(true)).unwrap();
    assert_eq!(r.ready, ["race.m4a"], "{r:?}");
    assert!(assets::get(&mac.conn, "race.m4a").unwrap().unwrap().have);
}

fn downloads_left(d: &Device) -> usize {
    ["audio", "assets"]
        .iter()
        .filter_map(|f| std::fs::read_dir(d.dir.clone().unwrap().join(f)).ok())
        .flatten()
        .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().starts_with(".download-")))
        .count()
}

/// Out of space while a recording comes down: the files stop for the
/// round (`disk_full`), nothing is marked, and its hidden file is gone.
#[test]
fn a_full_disk_while_a_recording_comes_down_leaves_nothing() {
    fn no_space(f: &mut std::fs::File, b: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        f.write_all(&b[..b.len() / 2])?;
        Err(std::io::Error::from_raw_os_error(28))
    }
    let (_files, mut phone, mac) = devices();
    let n = phone.create("SYNC TEST full", None, "this:");
    record(&mut phone, &n, "full.m4a", &recording(8, 0));
    phone.sync();
    sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    mac.sync();
    let full = FileOptions { write_part: no_space, ..takes(true) };
    let r = sync_files(&mac.conn, &mac.t, &full).unwrap();
    assert!(r.disk_full && r.ready.is_empty(), "{r:?}");
    assert_eq!(audio_file(&mac, "full.m4a"), None);
    assert!(!assets::get(&mac.conn, "full.m4a").unwrap().unwrap().have);
    assert_eq!(downloads_left(&mac), 0);
}

/// A download cut off by a crash leaves its hidden file (up to 200 MiB):
/// the files' first round removes those over an hour old, in `audio/` and
/// `assets/`, and leaves a fresh one and anything else.
#[test]
fn old_cut_off_downloads_are_removed() {
    let (_files, phone, _mac) = devices();
    let dir = phone.dir.clone().unwrap();
    let two_hours = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
    for d in ["audio", "assets"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        std::fs::File::create(dir.join(d).join(".download-old")).unwrap().set_modified(two_hours).unwrap();
        std::fs::write(dir.join(d).join(".download-fresh"), b"x").unwrap();
        std::fs::File::create(dir.join(d).join(".kept")).unwrap().set_modified(two_hours).unwrap();
    }
    sync_files(&phone.conn, &phone.t, &takes(true)).unwrap();
    for d in ["audio", "assets"] {
        let mut left: Vec<String> = std::fs::read_dir(dir.join(d)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, [".download-fresh", ".kept"], "{d}");
    }
}
