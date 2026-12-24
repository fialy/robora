//! `ai-undo.db` on its own: made-up entries in a temporary folder.
use super::*;
use learning_skills_core::{Library, format::markdown};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-ai-undo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A library file with one note (uid "u-1"), for the uids.
fn lib_conn(d: &Path) -> Connection {
    let c = crate::persistence::open_at(&d.join("library.db")).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("SYNC TEST one", None).unwrap();
    lib.get_mut(id).unwrap().blocks = markdown::from_markdown("first words");
    crate::persistence::save_changes_in(&c, &mut lib, 100).unwrap();
    c
}

fn first_id(lib: &Connection) -> (DocId, String) {
    lib.query_row("SELECT id, uid FROM cards ORDER BY id LIMIT 1", [], |r| Ok((DocId(r.get::<_, i64>(0)? as u64), r.get(1)?))).unwrap()
}

fn entry(id: u64, at: i64, note: DocId, before: &str, after: &str) -> Entry {
    let doc = |md: &str| {
        let mut d = Document { title: RichText::plain("SYNC TEST one"), ..Default::default() };
        d.blocks = markdown::from_markdown(md);
        d
    };
    Entry {
        id,
        what: format!("Edited 1 paragraph in \u{201C}SYNC TEST one\u{201D} ({id})"),
        at,
        notes: vec![Touched { id: note, before: Some(doc(before)), after: Some(doc(after)), place_before: Some((None, 0)), place_after: Some((None, 0)) }],
        undone: false,
        outcome: None,
        turn: Some(7),
    }
}

/// Written and read back: the same entry, block ids and all.
#[test]
fn an_entry_reads_back_as_it_was_written() {
    let d = dir("round");
    let lib = lib_conn(&d);
    let (note, _) = first_id(&lib);
    let f = open_at(&d.join(FILE)).unwrap();
    let e = entry(5, 1_000, note, "first words", "**changed** words\n\n- a list");
    save_in(&f, &lib, &e, false, 1_000).unwrap();
    let back = read_in(&f).unwrap();
    assert_eq!(back.len(), 1);
    let (a, b) = (&back[0], &e);
    assert_eq!((a.id, a.at, &a.what, a.turn, a.undone), (b.id, b.at, &b.what, b.turn, b.undone));
    assert_eq!(a.notes[0].before, b.notes[0].before);
    assert_eq!(a.notes[0].after, b.notes[0].after);
    assert_eq!((a.notes[0].place_before, a.notes[0].place_after), (b.notes[0].place_before, b.notes[0].place_after));
    set_state_in(&f, 5, true, Some("Undone, except it")).unwrap();
    let back = read_in(&f).unwrap();
    assert!(back[0].undone);
    assert_eq!(back[0].outcome.as_deref(), Some("Undone, except it"));
}

/// 6. 201 entries keep 200; one older than 30 days goes; over 50 MB the
/// oldest go first.
#[test]
fn the_file_is_pruned_by_count_age_and_size() {
    let d = dir("prune");
    let lib = lib_conn(&d);
    let (note, _) = first_id(&lib);
    let f = open_at(&d.join(FILE)).unwrap();
    let now = 10_000_000;
    for i in 1..=201 {
        save_in(&f, &lib, &entry(i, now, note, "a", "b"), false, now).unwrap();
    }
    let ids: Vec<u64> = read_in(&f).unwrap().iter().map(|e| e.id).collect();
    assert_eq!((ids.len(), ids[0], *ids.last().unwrap()), (200, 2, 201), "the oldest went");
    save_in(&f, &lib, &entry(300, now - KEEP_SECS - 1, note, "a", "b"), false, now).unwrap();
    assert!(read_in(&f).unwrap().iter().all(|e| e.id != 300), "older than 30 days");
    // Two entries of 30 MB each: only the newer stays.
    let big = "x".repeat(30 * 1024 * 1024);
    let f2 = open_at(&d.join("big.db")).unwrap();
    save_in(&f2, &lib, &entry(1, now, note, "a", &big), false, now).unwrap();
    save_in(&f2, &lib, &entry(2, now, note, "a", &big), false, now).unwrap();
    assert_eq!(read_in(&f2).unwrap().iter().map(|e| e.id).collect::<Vec<_>>(), [2]);
}

/// 7. A damaged file: the list starts empty, the file is set aside (not
/// removed), and the library isn't touched.
#[test]
fn a_damaged_file_is_set_aside_and_the_list_starts_empty() {
    let d = dir("damaged");
    let lib = lib_conn(&d);
    drop(lib);
    let before = std::fs::read(d.join("library.db")).unwrap();
    std::fs::write(d.join(FILE), b"not a database at all, SYNC TEST").unwrap();
    let Loaded::SetAside(aside) = load_at(&d.join(FILE)) else { panic!("read as if fine") };
    assert!(!d.join(FILE).exists());
    assert_eq!(std::fs::read(&aside).unwrap(), b"not a database at all, SYNC TEST", "kept, under its dated name");
    assert!(aside.file_name().unwrap().to_string_lossy().starts_with("ai-undo.db.unreadable-"));
    assert_eq!(std::fs::read(d.join("library.db")).unwrap(), before, "library.db untouched");
    assert!(matches!(load_at(&d.join(FILE)), Loaded::Entries(e) if e.is_empty()), "the next launch: empty, nothing said");
}

/// 7, newer (follow-up 4): a newer version's file is left in place,
/// byte for byte, so that version keeps its list.
#[test]
fn a_newer_versions_file_is_left_as_it_is() {
    let d = dir("newer");
    let c = Connection::open(d.join(FILE)).unwrap();
    c.execute_batch("PRAGMA user_version = 9; CREATE TABLE later(x TEXT); INSERT INTO later VALUES ('SYNC TEST newer');").unwrap();
    drop(c);
    let before = std::fs::read(d.join(FILE)).unwrap();
    assert!(matches!(load_at(&d.join(FILE)), Loaded::Newer));
    assert_eq!(std::fs::read(d.join(FILE)).unwrap(), before, "untouched");
    assert!(!side(&d.join(FILE), "-wal").exists(), "no log made");
    assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("unreadable")), "nothing set aside");
}

/// 8. The backup mark is set on a new file, the same bytes macOS writes
/// for `NSURLIsExcludedFromBackupKey` (`tmutil addexclusion`).
#[test]
fn the_file_is_marked_to_stay_out_of_backups() {
    use std::os::unix::ffi::OsStrExt;
    let d = dir("mark");
    let p = d.join(FILE);
    open_at(&p).unwrap();
    assert!(excluded_from_backups(&p));
    let path = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    let name = std::ffi::CString::new(BACKUP_MARK).unwrap();
    let mut buf = [0u8; 128];
    // SAFETY: the buffer outlives the call and its length is given.
    let n = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
    assert_eq!(n, 61);
    assert!(buf[..n as usize].windows(17).any(|w| w == b"com.apple.backupd"));
}

/// 5. Deleted for good: the note's text leaves the file; the entry says
/// so; an entry with nothing left can't be undone.
#[test]
fn a_note_deleted_for_good_leaves_the_file() {
    let d = dir("strip");
    let lib = lib_conn(&d);
    let (note, uid) = first_id(&lib);
    let f = open_at(&d.join(FILE)).unwrap();
    save_in(&f, &lib, &entry(1, 1_000, note, "SECRET-BEFORE", "SECRET-AFTER"), false, 1_000).unwrap();
    assert_eq!(strip_in(&f, &[uid]).unwrap(), [(1, note)]);
    let raw: String = f.query_row("SELECT what || notes FROM entries", [], |r| r.get(0)).unwrap();
    assert!(!raw.contains("SECRET-BEFORE") && !raw.contains("SECRET-AFTER"), "{raw}");
    let back = read_in(&f).unwrap();
    assert!(!back[0].can_undo());
    assert_eq!(back[0].what, format!("Changed {GONE_FOR_GOOD}"));
    // Nothing of it in the file's pages or its log either.
    for p in [d.join(FILE), side(&d.join(FILE), "-wal")] {
        let bytes = std::fs::read(&p).unwrap_or_default();
        assert!(!bytes.windows(13).any(|w| w == b"SECRET-BEFORE"), "{}", p.display());
        assert!(!bytes.windows(12).any(|w| w == b"SECRET-AFTER"), "{}", p.display());
    }
}

/// Made while the app was closed: listed so.
#[test]
fn an_entry_made_while_closed_says_so() {
    let d = dir("closed");
    let lib = lib_conn(&d);
    let (note, _) = first_id(&lib);
    let f = open_at(&d.join(FILE)).unwrap();
    save_in(&f, &lib, &entry(1, 1_000, note, "a", "b"), true, 1_000).unwrap();
    assert!(read_in(&f).unwrap()[0].what.ends_with(WHILE_CLOSED));
}

/// A pruned entry's text leaves the file's pages and its log, as a
/// stripped one's does.
#[test]
fn a_pruned_entry_leaves_the_file_and_its_log() {
    let d = dir("prune-wal");
    let lib = lib_conn(&d);
    let (note, _) = first_id(&lib);
    let f = open_at(&d.join(FILE)).unwrap();
    let now = 10_000_000;
    save_in(&f, &lib, &entry(1, now, note, "kept", "kept too"), false, now).unwrap();
    // Older than 30 days: written, then pruned in the same save.
    save_in(&f, &lib, &entry(2, now - KEEP_SECS - 1, note, "PRUNED-BEFORE", "PRUNED-AFTER"), false, now).unwrap();
    assert_eq!(read_in(&f).unwrap().iter().map(|e| e.id).collect::<Vec<_>>(), [1]);
    for p in [d.join(FILE), side(&d.join(FILE), "-wal")] {
        let bytes = std::fs::read(&p).unwrap_or_default();
        assert!(!bytes.windows(13).any(|w| w == b"PRUNED-BEFORE"), "{}", p.display());
    }
}
