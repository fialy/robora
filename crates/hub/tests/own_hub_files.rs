//! The Mac's own hub takes a File block's file (`files/<name>`, file-sync
//! step 3) the way it takes a picture the Mac wrote itself: only the file
//! already in its `assets/files/`, byte for byte, and only one that passes
//! the wire's check (`files::check_upload`). It never writes a file.

use learning_skills_hub::{Hub, LocalWithAssets, SqliteStorage};
use learning_skills_store::assets::sha256_hex;
use learning_skills_store::files;
use learning_skills_sync::{Transport, TransportError};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const PDF: &[u8] = b"%PDF-1.7\nsome pages";

fn mac(name: &str) -> (PathBuf, rusqlite::Connection, LocalWithAssets) {
    let dir = std::env::temp_dir().join(format!("lsa-own-files-{name}-{}-{}", std::process::id(), learning_skills_core::block::random_block_id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let db = dir.join("library.db");
    let conn = learning_skills_store::open_at(&db).unwrap();
    let hub = Arc::new(Mutex::new(Hub::new(Box::new(SqliteStorage::open(&db).unwrap()), "local", "lib-own-files")));
    (dir.clone(), conn, LocalWithAssets { hub, assets: dir.join("assets") })
}

fn refused(r: Result<(), TransportError>) -> bool {
    matches!(r, Err(TransportError::Permanent(_)))
}

#[test]
fn a_file_the_mac_stored_is_taken_by_its_own_hub_and_left_as_it_is() {
    let (dir, conn, t) = mac("taken");
    let bare = files::add(&conn, PDF, "notes.pdf").unwrap();
    let wire = format!("{}{bare}", files::WIRE_PREFIX);
    assert_eq!(t.put_asset(&wire, PDF, &sha256_hex(PDF)), Ok(()));
    assert_eq!(t.put_asset(&wire, PDF, &sha256_hex(PDF)), Ok(()), "again: the same answer");
    assert_eq!(std::fs::read(dir.join("assets/files").join(&bare)).unwrap(), PDF, "untouched");
}

#[test]
fn the_own_hub_refuses_a_file_it_hasnt_or_one_that_fails_the_check() {
    let (dir, conn, t) = mac("refused");
    let bare = files::add(&conn, PDF, "notes.pdf").unwrap();
    let wire = format!("files/{bare}");
    let other = b"%PDF-1.4 other pages";
    // Not in its folder: it never writes one.
    let absent = format!("files/{}-absent.pdf", &sha256_hex(other)[..8]);
    assert!(refused(t.put_asset(&absent, other, &sha256_hex(other))));
    assert!(!dir.join("assets/files").join(absent.trim_start_matches("files/")).exists(), "nothing written");
    // Other bytes under its name, or a hash that isn't theirs.
    assert!(refused(t.put_asset(&wire, other, &sha256_hex(other))));
    assert!(refused(t.put_asset(&wire, PDF, &sha256_hex(other))));
    // A script named .pdf, even sitting in its folder under its own hash.
    let script = b"#!/bin/sh\nrm -rf ~\n";
    let fake = format!("{}-run.pdf", &sha256_hex(script)[..8]);
    std::fs::write(dir.join("assets/files").join(&fake), script).unwrap();
    assert!(refused(t.put_asset(&format!("files/{fake}"), script, &sha256_hex(script))));
    // Names out of the folder, before anything is read.
    for bad in ["files/../library.db", "files/", "files/a/b.pdf", "files/.hidden.pdf"] {
        assert!(refused(t.put_asset(bad, PDF, &sha256_hex(PDF))), "{bad}");
    }
}

#[test]
fn a_link_in_the_folder_is_not_followed() {
    let (dir, _conn, t) = mac("link");
    let outside = dir.join("outside.pdf");
    std::fs::write(&outside, PDF).unwrap();
    std::fs::create_dir_all(dir.join("assets/files")).unwrap();
    let bare = format!("{}-linked.pdf", &sha256_hex(PDF)[..8]);
    std::os::unix::fs::symlink(&outside, dir.join("assets/files").join(&bare)).unwrap();
    assert!(refused(t.put_asset(&format!("files/{bare}"), PDF, &sha256_hex(PDF))));
}
