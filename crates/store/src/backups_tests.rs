//! Only in temporary folders made here, never the app's own folder or a
//! copy of it: every file is made up.

use super::*;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A folder of its own in the temp dir, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("lsk-backups-{}-{name}-{}", std::process::id(), crate::log::new_uid()));
        fs::create_dir(&p).unwrap();
        Dir(p)
    }
    fn db(&self) -> PathBuf {
        self.0.join("library.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A small real library at `db`, with one note.
fn library(db: &Path) -> Connection {
    let conn = crate::open_at(db).unwrap();
    let mut lib = crate::read_library(&conn).unwrap();
    lib.create_note("SYNC TEST backups", None).unwrap();
    crate::save_changes_in(&conn, &mut lib, crate::now()).unwrap();
    conn
}

/// Every file and folder under `dir`, with its bytes (folders and links
/// by what they are).
fn everything(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.file_type().is_symlink() {
                out.insert(rel, format!("link to {}", fs::read_link(&p).unwrap().display()).into_bytes());
            } else if m.is_dir() {
                out.insert(rel.clone() + "/", vec![]);
                walk(base, &p, out);
            } else {
                out.insert(rel, fs::read(&p).unwrap());
            }
        }
    }
    walk(dir, dir, &mut out);
    out
}

fn record(dir: &Path, entries: &[Entry]) {
    write_manifest(dir, &Manifest { backups: entries.to_vec() }).unwrap();
}

fn entry(name: &str, label: &str, bytes: u64, created_ms: i64) -> Entry {
    Entry { name: name.into(), label: label.into(), bytes, created_ms, kind: "automatic".into() }
}

/// The folder the task lists: seven recorded automatic backups, and
/// everything that must never be touched. Returns the recorded names,
/// oldest first, and the symlink's target folder (outside).
struct Made {
    recorded: Vec<String>,
    outside: Dir,
}

fn the_folder(d: &Dir) -> Made {
    let dir = &d.0;
    let mut recorded = vec![];
    let mut entries = vec![];
    for i in 0..7 {
        let label = AUTO_LABELS[i % AUTO_LABELS.len()];
        let name = format!("library.db.{label}-2026120{}-10000{}Z", i + 1, i);
        let bytes = format!("made-up backup {i}").into_bytes();
        fs::write(dir.join(&name), &bytes).unwrap();
        entries.push(entry(&name, label, bytes.len() as u64, 1_000 + i as i64));
        recorded.push(name);
    }
    // -wal and -shm beside the oldest recorded one.
    fs::write(dir.join(format!("{}-wal", recorded[0])), b"wal").unwrap();
    fs::write(dir.join(format!("{}-shm", recorded[0])), b"shm").unwrap();
    // Back Up Now's, and builder-ios's form of it.
    fs::write(dir.join("library.db.backup-20261201-120000Z"), b"his own").unwrap();
    fs::write(dir.join("library.db.backup-1766400000"), b"his own too").unwrap();
    // Unrecorded, named like the app's.
    fs::write(dir.join("library.db.pre-ios-checks-20261101-090000Z"), b"old one").unwrap();
    // Its -wal and -shm, as his older copies have (pages, so note text).
    fs::write(dir.join("library.db.pre-ios-checks-20261101-090000Z-wal"), b"old wal").unwrap();
    fs::write(dir.join("library.db.pre-ios-checks-20261101-090000Z-shm"), b"old shm!").unwrap();
    fs::write(dir.join("library.db.pre-sync-20261001-090000Z"), b"old sync one").unwrap();
    // Coordination's dated copy.
    fs::write(dir.join("library-backup-2026-12-23-1219-x.db"), b"coordination's").unwrap();
    // A folder of pictures from before.
    fs::create_dir(dir.join("assets.pre-pictures-20261001")).unwrap();
    fs::write(dir.join("assets.pre-pictures-20261001/a.png"), b"png").unwrap();
    // A recorded name that's a symlink to a file outside, oldest of all.
    let outside = Dir::new("outside");
    fs::write(outside.0.join("target"), b"outside, never removed").unwrap();
    let link = "library.db.pre-sync-20261111-000000Z";
    std::os::unix::fs::symlink(outside.0.join("target"), dir.join(link)).unwrap();
    entries.push(entry(link, "pre-sync", 22, 1));
    // A recorded name whose file changed size since.
    let swapped = "library.db.pre-chat-sync-20261112-000000Z";
    fs::write(dir.join(swapped), b"something else entirely").unwrap();
    entries.push(entry(swapped, "pre-chat-sync", 3, 2));
    // A recorded name that would leave the folder.
    entries.push(entry("../x", "pre-sync", 3, 3));
    record(dir, &entries);
    Made { recorded, outside }
}

/// `everything` but the library's own files, which opening changes.
fn all_but_the_library(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut m = everything(dir);
    m.retain(|n, _| !["library.db", "library.db-wal", "library.db-shm"].contains(&n.as_str()));
    m
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn an_automatic_backup_keeps_the_five_newest_and_removes_the_two_oldest_with_their_wal_and_shm() {
    let d = Dir::new("five");
    let made = the_folder(&d);
    let conn = library(&d.db());
    let before = everything(&d.0);
    let outside_before = everything(&made.outside.0);

    let new = auto_backup(&conn, &d.db(), "pre-sync").unwrap();

    let names = names_in(&d.0);
    for old in &made.recorded[..3] {
        assert!(!names.contains(old), "{old} should be gone: {names:?}");
    }
    for keep in &made.recorded[3..] {
        assert!(names.contains(keep), "{keep} should stay: {names:?}");
    }
    let new_name = new.file_name().unwrap().to_string_lossy().into_owned();
    assert!(names.contains(&new_name), "the new one stays");
    assert!(!names.contains(&format!("{}-wal", made.recorded[0])) && !names.contains(&format!("{}-shm", made.recorded[0])));

    // Everything else: every byte and name as it was.
    let after = everything(&d.0);
    for (name, bytes) in &before {
        if made.recorded[..3].iter().any(|r| name.starts_with(r.as_str())) || name == MANIFEST || name.starts_with("library.db") && !name.starts_with("library.db.") {
            continue;
        }
        assert_eq!(after.get(name), Some(bytes), "{name} changed or went");
    }
    assert_eq!(everything(&made.outside.0), outside_before, "nothing outside the folder changed");

    // The manifest: the five newest, the new one among them; the swapped
    // and the link entries dropped, their files left. `../x` isn't this
    // library's name, so it's never acted on and stays as it was.
    let m = read_manifest(&d.0);
    assert!(m.backups.iter().any(|e| e.name == "../x"));
    let mut kept: Vec<&str> = m.backups.iter().map(|e| e.name.as_str()).filter(|n| n.starts_with("library.db.")).collect();
    kept.sort();
    let mut want: Vec<&str> = made.recorded[3..].iter().map(String::as_str).chain([new_name.as_str()]).collect();
    want.sort();
    assert_eq!(kept, want);
}

#[test]
fn another_librarys_recorded_backups_in_the_same_folder_are_never_pruned() {
    let d = Dir::new("other");
    let conn = library(&d.db());
    let mut entries = vec![];
    for i in 0..7 {
        let name = format!("other.db.pre-sync-2026120{}-000000Z", i + 1);
        fs::write(d.0.join(&name), b"other").unwrap();
        entries.push(entry(&name, "pre-sync", 5, i));
    }
    record(&d.0, &entries);
    auto_backup(&conn, &d.db(), "pre-sync").unwrap();
    for e in &entries {
        assert!(d.0.join(&e.name).exists(), "{} is another library's", e.name);
    }
}

#[test]
fn opening_the_store_or_pruning_without_a_new_backup_removes_nothing() {
    let d = Dir::new("nothing");
    let made = the_folder(&d);
    {
        let conn = library(&d.db());
        drop(conn);
    }
    let before = all_but_the_library(&d.0);
    let _again = crate::open_at(&d.db()).unwrap();
    assert_eq!(all_but_the_library(&d.0), before, "opening removed nothing");
    // Pruning names the backup just made; with none, or one that isn't
    // the newest recorded, nothing goes.
    assert_eq!(prune_automatic(&d.db(), "library.db.pre-sync-20990101-000000Z"), 0);
    assert_eq!(prune_automatic(&d.db(), &made.recorded[2]), 0);
    assert_eq!(all_but_the_library(&d.0), before, "pruning without a new backup removed nothing");
}

#[test]
fn a_backup_that_fails_its_check_is_removed_and_every_other_file_is_as_it_was() {
    let d = Dir::new("damaged");
    // Older backups (recorded and not, some with a -wal and -shm), names
    // that only look like one, and the library itself beside it.
    let made = the_folder(&d);
    fs::write(d.0.join("library.db.pre-sync-"), b"looks like one").unwrap();
    fs::write(d.0.join("library.db.pre-sync-20991231-235959Z-wal"), b"looks like its wal").unwrap();
    let conn = library(&d.db());
    let before = everything(&d.0);
    let outside_before = everything(&made.outside.0);
    assert!(before.contains_key("library.db") && before.contains_key(MANIFEST));
    DAMAGE_NEXT.with(|f| f.set(true));
    let r = auto_backup(&conn, &d.db(), "pre-sync");
    DAMAGE_NEXT.with(|f| f.set(false));
    let err = r.unwrap_err();
    assert!(err.contains("didn't pass its check") && err.contains("removed"), "{err}");
    // Not recorded, nothing pruned, the failed copy gone: every name and
    // byte in the folder as before, the library and the record too.
    let after = everything(&d.0);
    assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
    for (name, bytes) in &before {
        // SQLite's own index of the library's -wal, which reading it for
        // the copy rewrites; the library and its -wal are compared.
        if name != "library.db-shm" {
            assert!(after.get(name) == Some(bytes), "{name} changed");
        }
    }
    assert_eq!(everything(&made.outside.0), outside_before, "nothing outside the folder changed");
}

/// An old library (no note ids yet): opening it converts it, behind a
/// `pre-sync` copy.
fn an_old_library(db: &Path) {
    let c = Connection::open(db).unwrap();
    c.execute_batch(
        "CREATE TABLE cards (id INTEGER PRIMARY KEY, parent INTEGER, position INTEGER NOT NULL DEFAULT 0,
           slug TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', body_xml TEXT NOT NULL DEFAULT '',
           created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL);
         INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (1, NULL, 0, 'a', 'SYNC TEST A', 1, 1);",
    )
    .unwrap();
}

fn has_note_ids(db: &Path) -> bool {
    let c = Connection::open(db).unwrap();
    c.query_row("SELECT count(*) FROM pragma_table_info('cards') WHERE name = 'uid'", [], |r| r.get::<_, i64>(0)).unwrap() == 1
}

#[test]
fn three_launches_whose_copy_fails_its_check_leave_no_copy_and_convert_nothing() {
    let d = Dir::new("three");
    an_old_library(&d.db());
    for launch in 1..=3 {
        DAMAGE_NEXT.with(|f| f.set(true));
        let r = crate::open_at(&d.db());
        DAMAGE_NEXT.with(|f| f.set(false));
        let err = r.err().unwrap_or_else(|| panic!("launch {launch} opened over a failed copy")).to_string();
        assert!(err.contains("not migrating") && err.contains("didn't pass its check"), "launch {launch}: {err}");
        let copies: Vec<String> = names_in(&d.0).into_iter().filter(|n| n.starts_with("library.db.")).collect();
        assert!(copies.is_empty(), "launch {launch} left {copies:?}");
        assert!(!has_note_ids(&d.db()), "launch {launch} converted without a good copy");
        assert!(read_manifest(&d.0).backups.is_empty(), "launch {launch} recorded a failed copy");
    }
    // The next launch, its copy good: converted, the copy kept and recorded.
    let _c = crate::open_at(&d.db()).unwrap();
    assert!(has_note_ids(&d.db()));
    let m = read_manifest(&d.0);
    assert_eq!(m.backups.len(), 1, "{:?}", names_in(&d.0));
    assert!(plain_file(&d.0.join(&m.backups[0].name)));
}

#[test]
fn a_backup_that_passes_its_check_is_kept_and_recorded() {
    let d = Dir::new("good");
    let conn = library(&d.db());
    let new = auto_backup(&conn, &d.db(), "pre-sync").unwrap();
    let name = new.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(new.parent(), Some(d.0.as_path()));
    let copy = Connection::open_with_flags(&new, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(copy.query_row("SELECT count(*) FROM cards WHERE title = 'SYNC TEST backups'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    let m = read_manifest(&d.0);
    assert_eq!(m.backups.len(), 1);
    assert_eq!((m.backups[0].name.as_str(), m.backups[0].label.as_str()), (name.as_str(), "pre-sync"));
    assert_eq!(m.backups[0].bytes, fs::metadata(&new).unwrap().len());
}

#[test]
fn the_pre_sync_migration_records_its_backup() {
    let d = Dir::new("pre-sync");
    {
        let c = Connection::open(d.db()).unwrap();
        c.execute_batch(
            "CREATE TABLE cards (id INTEGER PRIMARY KEY, parent INTEGER, position INTEGER NOT NULL DEFAULT 0,
               slug TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', body_xml TEXT NOT NULL DEFAULT '',
               created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL);
             INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (1, NULL, 0, 'a', 'SYNC TEST A', 1, 1);",
        )
        .unwrap();
    }
    let _c = crate::open_at(&d.db()).unwrap();
    let m = read_manifest(&d.0);
    assert_eq!(m.backups.len(), 1, "{:?}", names_in(&d.0));
    let e = &m.backups[0];
    assert_eq!(e.label, "pre-sync");
    assert!(e.name.starts_with("library.db.pre-sync-"), "{}", e.name);
    assert_eq!(fs::metadata(d.0.join(&e.name)).unwrap().len(), e.bytes);
}

#[test]
fn the_chat_session_migration_records_its_backup() {
    let d = Dir::new("chat-session");
    {
        let c = library(&d.db());
        // As an older build left it: no `claude_session` yet.
        crate::chat::chat_schema(&c).unwrap();
        c.execute_batch("ALTER TABLE chats DROP COLUMN claude_session").unwrap();
    }
    let c = crate::open_at(&d.db()).unwrap();
    crate::chat::chat_schema(&c).unwrap();
    let m = read_manifest(&d.0);
    assert!(m.backups.iter().any(|e| e.label == "pre-chat-session" && e.name.starts_with("library.db.pre-chat-session-")), "{:?} {:?}", m.backups, names_in(&d.0));
}

#[test]
fn old_backups_lists_only_unrecorded_pre_files_and_removes_exactly_the_names_given() {
    let d = Dir::new("old");
    let made = the_folder(&d);
    let mut old: Vec<String> = old_backups(&d.db()).into_iter().map(|b| b.name).collect();
    old.sort();
    assert_eq!(old, vec!["library.db.pre-ios-checks-20261101-090000Z".to_string(), "library.db.pre-sync-20261001-090000Z".to_string()]);
    assert!(old_backups(&d.db()).iter().all(|b| b.bytes > 0 && b.created > 0));
    let ios = old_backups(&d.db()).into_iter().find(|b| b.name.contains("ios-checks")).unwrap();
    assert_eq!(ios.bytes, (b"old one".len() + b"old wal".len() + b"old shm!".len()) as u64, "its size with its -wal and -shm");

    let before = everything(&d.0);
    let r = remove_old_backups(
        &d.db(),
        &[
            "library.db.pre-ios-checks-20261101-090000Z".into(),
            "../library.db.pre-sync-20261001-090000Z".into(),
            "sub/library.db.pre-sync-20261001-090000Z".into(),
            "library.db.pre-sync-20261111-000000Z".into(), // the symlink
            "library.db.backup-20261201-120000Z".into(),   // Back Up Now's
            made.recorded[0].clone(),                       // recorded: not an old one
        ],
    );
    assert_eq!(r.removed, vec!["library.db.pre-ios-checks-20261101-090000Z".to_string()]);
    assert_eq!(r.refused.len(), 5, "{:?}", r.refused);
    let after = everything(&d.0);
    for side in ["-wal", "-shm"] {
        assert!(!after.contains_key(&format!("library.db.pre-ios-checks-20261101-090000Z{side}")), "its {side} went with it");
    }
    for (name, bytes) in &before {
        if !name.starts_with("library.db.pre-ios-checks-20261101-090000Z") {
            assert_eq!(after.get(name), Some(bytes), "{name} changed or went");
        }
    }
    assert!(!after.contains_key("library.db.pre-ios-checks-20261101-090000Z"));
    assert!(made.outside.0.join("target").exists());
}

#[test]
fn a_manifest_written_halfway_leaves_the_old_one_whole() {
    let d = Dir::new("halfway");
    let old = vec![entry("library.db.pre-sync-20261201-000000Z", "pre-sync", 3, 1)];
    record(&d.0, &old);
    let whole = fs::read(d.0.join(MANIFEST)).unwrap();
    CRASH_BEFORE_RENAME.with(|f| f.set(true));
    let r = write_manifest(&d.0, &Manifest { backups: vec![] });
    CRASH_BEFORE_RENAME.with(|f| f.set(false));
    assert!(r.is_err());
    assert_eq!(fs::read(d.0.join(MANIFEST)).unwrap(), whole, "the old manifest is whole");
    assert_eq!(read_manifest(&d.0).backups, old);
    // Its mode: only his.
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(d.0.join(MANIFEST)).unwrap().permissions().mode() & 0o777, 0o600);
    // And the next write goes through, over the half-written temp file.
    write_manifest(&d.0, &Manifest { backups: vec![] }).unwrap();
    assert!(read_manifest(&d.0).backups.is_empty());
}

#[test]
fn a_record_that_doesnt_read_is_left_as_it_is_and_nothing_is_removed() {
    let d = Dir::new("unreadable");
    let _made = the_folder(&d);
    fs::write(d.0.join(MANIFEST), b"{ \"backups\": [ half").unwrap();
    let conn = library(&d.db());
    let before = all_but_the_library(&d.0);
    let new = auto_backup(&conn, &d.db(), "pre-sync").expect("the backup itself is made");
    let after = all_but_the_library(&d.0);
    assert_eq!(after.get(MANIFEST), before.get(MANIFEST), "the record is left as it was");
    for name in before.keys() {
        assert!(after.contains_key(name), "{name} was removed");
    }
    assert!(new.exists(), "the new backup is there");
    assert!(old_backups(&d.db()).is_empty(), "no record to tell which are old: none offered");
    let r = remove_old_backups(&d.db(), &["library.db.pre-ios-checks-20261101-090000Z".into()]);
    assert!(r.removed.is_empty() && r.refused.len() == 1, "{r:?}");
    assert!(d.0.join("library.db.pre-ios-checks-20261101-090000Z").exists());
}

#[test]
fn the_one_off_offer_is_answered_once() {
    let d = Dir::new("answered");
    let conn = library(&d.db());
    assert!(!old_backups_answered(&conn));
    set_old_backups_answered(&conn).unwrap();
    assert!(old_backups_answered(&conn));
    drop(conn);
    assert!(old_backups_answered(&crate::open_at(&d.db()).unwrap()), "kept in the library");
}
