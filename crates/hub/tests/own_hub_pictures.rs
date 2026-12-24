//! The Mac syncs with its own hub, which serves the same assets folder.
//! A picture the Mac wrote there itself (a pack's) is already in the hub:
//! the hub accepts it once it has checked the file's hash, so it's marked
//! pushed once and never retried. The hub never takes another file under
//! that name, and a name outside the folder is refused before any file
//! is read.

use learning_skills_hub::testing::TINY_PNG;
use learning_skills_hub::{Hub, LocalWithAssets, SqliteStorage};
use learning_skills_store::assets::{self, sha256_hex};
use learning_skills_store::log;
use learning_skills_sync::{FileOptions, Transport, TransportError, sync_files, sync_once};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const LIBRARY: &str = "lib-own-hub";

fn mac(name: &str) -> (PathBuf, rusqlite::Connection, LocalWithAssets) {
    let dir = std::env::temp_dir().join(format!("lsa-own-hub-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let db = dir.join("library.db");
    let conn = learning_skills_store::open_at(&db).unwrap();
    log::enable_sync(&conn, Some(LIBRARY)).unwrap();
    let hub = Arc::new(Mutex::new(Hub::new(Box::new(SqliteStorage::open(&db).unwrap()), "local", LIBRARY)));
    (dir.clone(), conn, LocalWithAssets { hub, assets: dir.join("assets") })
}

fn png(c: u8) -> Vec<u8> {
    let mut b = TINY_PNG.to_vec();
    b.push(c); // after IEND: still a PNG, another hash
    b
}

#[test]
fn a_pack_picture_already_in_the_mac_s_own_hub_is_marked_pushed_once() {
    let (dir, conn, t) = mac("pack");
    let name = "0123456789ab.png";
    std::fs::write(dir.join("assets").join(name), png(1)).unwrap();
    assets::record_added(&conn, name).unwrap();
    assert!(!assets::get(&conn, name).unwrap().unwrap().pushed);

    let r = sync_once(&conn, &t).unwrap();
    assert_eq!(r.files.failed, vec![], "no \"takes no pictures\" failure");
    assert_eq!(r.files.pushed, 1);
    assert!(assets::get(&conn, name).unwrap().unwrap().pushed);
    assert_eq!(std::fs::read(dir.join("assets").join(name)).unwrap(), png(1), "the file untouched");

    // The next round has nothing to send.
    assert!(assets::to_push(&conn).unwrap().is_empty());
    let r = sync_files(&conn, &t, &FileOptions::default()).unwrap();
    assert_eq!((r.pushed, r.failed.len()), (0, 0));
}

#[test]
fn the_own_hub_takes_only_the_file_it_already_has() {
    let (dir, _conn, t) = mac("checks");
    let name = "aaaabbbbcccc.png";
    std::fs::write(dir.join("assets").join(name), png(1)).unwrap();
    assert_eq!(t.put_asset(name, &png(1), &sha256_hex(&png(1))), Ok(()));

    // Another picture under that name: refused, and the file kept.
    let e = t.put_asset(name, &png(2), &sha256_hex(&png(2))).unwrap_err();
    assert!(matches!(&e, TransportError::Permanent(m) if m.contains("another picture has this name")), "{e:?}");
    assert_eq!(std::fs::read(dir.join("assets").join(name)).unwrap(), png(1));

    // Not there: still no uploads through this hub, and nothing written.
    let e = t.put_asset("ddddeeeeffff.png", &png(3), &sha256_hex(&png(3))).unwrap_err();
    assert!(matches!(&e, TransportError::Permanent(m) if m.contains("takes no pictures")), "{e:?}");
    assert!(!dir.join("assets/ddddeeeeffff.png").exists());

    // The bytes it's offered must be the file's too (a stale hash isn't
    // enough).
    let e = t.put_asset(name, &png(2), &sha256_hex(&png(1))).unwrap_err();
    assert!(matches!(e, TransportError::Permanent(_)), "{e:?}");
}

/// A name with `..` or a folder is refused before any file is read: a
/// matching file outside the folder (or in a subfolder) is never taken.
#[test]
fn a_name_outside_the_assets_folder_is_refused_before_any_hash() {
    let (dir, _conn, t) = mac("names");
    let bytes = png(4);
    let sha = sha256_hex(&bytes);
    std::fs::write(dir.join("outside.png"), &bytes).unwrap();
    std::fs::create_dir_all(dir.join("assets/sub")).unwrap();
    std::fs::write(dir.join("assets/sub/inside.png"), &bytes).unwrap();
    for bad in ["../outside.png", "sub/inside.png", "./sub/inside.png", "/etc/hosts", ""] {
        let e = t.put_asset(bad, &bytes, &sha).unwrap_err();
        assert!(matches!(&e, TransportError::Permanent(m) if m.contains("not a picture name")), "{bad}: {e:?}");
    }
    // A link in the folder to a matching file outside it: refused, never
    // followed.
    std::os::unix::fs::symlink(dir.join("outside.png"), dir.join("assets/linked.png")).unwrap();
    let e = t.put_asset("linked.png", &bytes, &sha).unwrap_err();
    assert!(matches!(e, TransportError::Permanent(_)), "{e:?}");
    // And a link to a matching file inside it: not a plain file either.
    std::fs::write(dir.join("assets/real.png"), &bytes).unwrap();
    std::os::unix::fs::symlink(dir.join("assets/real.png"), dir.join("assets/alias.png")).unwrap();
    let e = t.put_asset("alias.png", &bytes, &sha).unwrap_err();
    assert!(matches!(e, TransportError::Permanent(_)), "{e:?}");
}

/// The right picture is there and the offered hash is its own, but the
/// bytes sent with it are other ones: refused (an honest device always
/// sends the bytes of the hash it offers).
#[test]
fn the_own_hub_refuses_bytes_that_arent_the_offered_hash() {
    let (dir, _conn, t) = mac("wrong-bytes");
    let name = "ddddeeeeffff.png";
    std::fs::write(dir.join("assets").join(name), png(1)).unwrap();
    let e = t.put_asset(name, &png(2), &sha256_hex(&png(1))).unwrap_err();
    assert!(matches!(&e, TransportError::Permanent(m) if m.contains("don't match their hash")), "{e:?}");
    assert_eq!(std::fs::read(dir.join("assets").join(name)).unwrap(), png(1), "untouched");
}
