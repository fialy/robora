use super::*;
use learning_skills_core::{BlockId, Document, DocId};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-assets-{name}-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A real 3×2 PNG, colour `c`.
fn png(c: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([c, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 80"><rect x="4" y="4" width="72" height="72"/></svg>"#;

fn image_block(id: u64, src: &str) -> Block {
    Block::new(BlockId(id), BlockKind::Image { src: src.into(), alt: None, width: None })
}

fn rows(conn: &Connection) -> Vec<(String, Option<String>, bool, bool)> {
    conn.prepare("SELECT name, sha256, have, pushed FROM assets ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn sha256_is_hex_of_the_bytes() {
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

/// A library made before the table: opening it hashes the files in
/// `assets/` (have, pushed) and adds a `have = 0` row for each picture a
/// note names that isn't there. Folders, hidden files and web pictures
/// get no row. Opening again changes nothing.
#[test]
fn the_migration_hashes_existing_files_and_names_missing_ones() {
    let d = temp("migrate");
    let db = d.join("library.db");
    let assets = d.join("assets");
    std::fs::create_dir_all(assets.join("remote")).unwrap();
    std::fs::write(assets.join("aa11-shot.png"), png(1)).unwrap();
    std::fs::write(assets.join("drawing.svg"), SVG).unwrap();
    std::fs::write(assets.join(".DS_Store"), b"x").unwrap();
    std::fs::write(assets.join("remote/cached.png"), png(2)).unwrap();
    {
        // An old library: notes that name pictures, no `assets` table.
        let c = crate::open_at(&db).unwrap();
        c.execute("INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (1, NULL, 0, 'one', 'One', 1, 1)", []).unwrap();
        let doc = Document {
            blocks: vec![image_block(10, "aa11-shot.png"), image_block(11, "gone-01.png"), image_block(12, "https://e.x/a.png"), image_block(13, "drawing.svg")],
            ..Default::default()
        };
        crate::library_io::write_doc_blocks(&c, DocId(1), &doc).unwrap();
        c.execute("DELETE FROM assets", []).unwrap();
        c.execute("DROP TABLE assets", []).unwrap();
    }
    let c = crate::open_at(&db).unwrap();
    assert_eq!(
        rows(&c),
        vec![
            ("aa11-shot.png".into(), Some(sha256_hex(&png(1))), true, true),
            ("drawing.svg".into(), Some(sha256_hex(SVG.as_bytes())), true, true),
            ("gone-01.png".into(), None, false, true),
        ]
    );
    let a = get(&c, "aa11-shot.png").unwrap().unwrap();
    assert_eq!(a.size, Some(png(1).len() as i64));
    assert_eq!(status(&c).unwrap(), (1, 0));
    drop(c);
    let c = crate::open_at(&db).unwrap();
    assert_eq!(rows(&c).len(), 3);
    let _ = std::fs::remove_dir_all(&d);
}

/// A synced note (or a saved one) naming a picture this device hasn't got:
/// a `have = 0` row; one it has: hashed. Rows already there stay.
#[test]
fn a_note_naming_an_unknown_picture_adds_a_missing_row() {
    let d = temp("refs");
    let c = crate::open_at(&d.join("library.db")).unwrap();
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::write(d.join("assets/here.png"), png(3)).unwrap();
    let mut item = Block::new(BlockId(3), BlockKind::Bullet);
    item.children = vec![image_block(4, "nested.png")];
    let blocks = vec![image_block(1, "from-the-phone.jpg"), image_block(2, "here.png"), item, image_block(5, "/abs/x.png"), image_block(6, "http://e.x/y.png")];
    assert_eq!(refs(&blocks), vec!["from-the-phone.jpg", "here.png", "nested.png"]);
    note_refs(&c, &blocks).unwrap();
    assert_eq!(
        rows(&c),
        vec![
            ("from-the-phone.jpg".into(), None, false, true),
            ("here.png".into(), Some(sha256_hex(&png(3))), true, true),
            ("nested.png".into(), None, false, true),
        ]
    );
    // Saving a note: the same, through write_doc_blocks.
    c.execute("INSERT INTO cards(id, parent, position, slug, title, created_at, modified_at) VALUES (7, NULL, 0, 's', 'S', 1, 1)", []).unwrap();
    let doc = Document { blocks: vec![image_block(8, "pasted.png")], ..Default::default() };
    crate::library_io::write_doc_blocks(&c, DocId(7), &doc).unwrap();
    assert!(get(&c, "pasted.png").unwrap().is_some_and(|a| !a.have));
    // A row already there is kept as it is.
    c.execute("UPDATE assets SET have = 1, sha256 = 'x' WHERE name = 'nested.png'", []).unwrap();
    note_refs(&c, &blocks).unwrap();
    assert_eq!(get(&c, "nested.png").unwrap().unwrap().sha256.as_deref(), Some("x"));
    assert_eq!(status(&c).unwrap(), (2, 0));
    let _ = std::fs::remove_dir_all(&d);
}

/// A picture added on this device: stored and checked like any, waiting
/// to upload; the same picture again is the same file.
#[test]
fn the_same_picture_added_twice_is_stored_once() {
    let d = temp("add");
    let c = crate::open_at(&d.join("library.db")).unwrap();
    let a = add(&c, &png(4), "png", Some("IMG_0001")).unwrap();
    let b = add(&c, &png(4), "png", Some("IMG_0002")).unwrap();
    assert_eq!(a, b);
    assert!(a.ends_with("-IMG_0001.png"), "{a}");
    assert_eq!(std::fs::read_dir(d.join("assets")).unwrap().count(), 1);
    let row = get(&c, &a).unwrap().unwrap();
    assert_eq!((row.have, row.pushed, row.sha256), (true, false, Some(sha256_hex(&png(4)))));
    assert_eq!(status(&c).unwrap(), (0, 1));
    // Another picture is another file.
    assert_ne!(add(&c, &png(5), "png", None).unwrap(), a);
    // Refused like any.
    assert_eq!(add(&c, b"not a picture", "png", None), Err(ImageError::NotAPicture));
    assert_eq!(add(&c, &png(4), "bmp", None), Err(ImageError::Format("bmp".into())));
    let _ = std::fs::remove_dir_all(&d);
}

/// Names from outside become paths: only one plain component, with a
/// picture extension, inside the folder.
#[test]
fn names_from_outside_stay_inside_the_folder() {
    for ok in ["0a1b2c3d-Screenshot 2001-02-03 at 04.05.06.png", "a.svg", "截图 2026.JPG", "x.webp", "1b2c3d4e5f60.svg"] {
        assert_eq!(valid_name(ok), Ok(()), "{ok}");
    }
    let long = format!("{}.png", "x".repeat(197));
    assert_eq!(long.len(), 201);
    for bad in [
        "", "../x.png", "..", "a/../../b.png", "..%2Fx.png", "%2e%2e/x.png", "/etc/passwd.png", "a/b.png", "a\\b.png", "..\\x.png",
        "C:\\x.png", "x\u{0}.png", ".hidden.png", ".png", "x.png\n", "x.bmp", "x", "x.", "x.png.exe", "x.PNG ", &long,
    ] {
        assert!(valid_name(bad).is_err(), "{bad:?} taken");
    }
    let d = temp("path");
    assert_eq!(path_in(&d, "a.png"), Some(d.join("a.png")));
    assert_eq!(path_in(&d, "../a.png"), None);
    assert_eq!(path_in(&d, "/tmp/a.png"), None);
    let _ = std::fs::remove_dir_all(&d);
}

/// A picture written into `assets/` by this device's own hand (a pack's
/// import): recorded as made here, to go to the hub (`pushed = 0`). A
/// note saved afterwards doesn't turn it into "the hub has it". A
/// picture that already had a row keeps it as it was; a name that isn't
/// a file in the folder is refused.
#[test]
fn a_picture_added_here_by_file_waits_to_upload_and_keeps_an_old_row() {
    let d = temp("record-added");
    let conn = crate::open_at(&d.join("library.db")).unwrap();
    let assets = d.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    // One the phone had already, from the hub.
    std::fs::write(assets.join("old.png"), png(1)).unwrap();
    insert(&conn, "old.png", Some(&png(1)), true, true).unwrap();
    // One a pack just wrote.
    std::fs::write(assets.join("new.png"), png(2)).unwrap();
    record_added(&conn, "new.png").unwrap();
    record_added(&conn, "old.png").unwrap();
    // A note that shows both is saved: the save's own pass changes nothing.
    note_refs(&conn, &[image_block(1, "new.png"), image_block(2, "old.png")]).unwrap();
    assert_eq!(
        rows(&conn),
        vec![("new.png".into(), Some(sha256_hex(&png(2))), true, false), ("old.png".into(), Some(sha256_hex(&png(1))), true, true)]
    );
    assert_eq!(to_push(&conn).unwrap().iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["new.png"]);
    // Not a file here, or not a name: refused, and no row.
    assert!(record_added(&conn, "missing.png").is_err());
    assert!(record_added(&conn, "../library.db").is_err());
    assert_eq!(rows(&conn).len(), 2);
}

/// The hub's refusals are counted in their own table: a database from
/// before it (only `assets`) gets it on open, keeps every queued file as
/// it was, and opening again changes nothing.
#[test]
fn the_refusal_count_comes_with_an_upgrade_that_keeps_every_queued_file() {
    let dir = temp("refusals-upgrade");
    let db = dir.join("library.db");
    let conn = Connection::open(&db).unwrap();
    // Today's schema for pictures, with three waiting to go up.
    conn.execute_batch(
        "CREATE TABLE assets (name TEXT PRIMARY KEY, sha256 TEXT, size INTEGER, mime TEXT, created_at INTEGER NOT NULL DEFAULT 0, have INTEGER NOT NULL DEFAULT 0, pushed INTEGER NOT NULL DEFAULT 1);
         INSERT INTO assets VALUES ('a1.png', 'aa', 3, 'image/png', 1, 1, 0), ('b2.png', 'bb', 4, 'image/png', 2, 1, 0), ('c3.svg', NULL, NULL, NULL, 3, 0, 1);",
    )
    .unwrap();
    let before = rows(&conn);
    drop(conn);
    for _ in 0..2 {
        let conn = crate::open_at(&db).unwrap();
        assert_eq!(rows(&conn), before);
        assert_eq!(to_push(&conn).unwrap().len(), 2);
        assert_eq!(refusals(&conn, "a1.png", "aa").unwrap(), 0);
    }
    let conn = crate::open_at(&db).unwrap();
    assert_eq!(note_refusal(&conn, "a1.png", "aa").unwrap(), 1);
    assert_eq!(note_refusal(&conn, "a1.png", "aa").unwrap(), 2);
    // Other bytes start again from one; and the count is per name.
    assert_eq!(note_refusal(&conn, "a1.png", "a2").unwrap(), 1);
    assert_eq!(refusals(&conn, "a1.png", "aa").unwrap(), 0);
    assert_eq!(refusals(&conn, "b2.png", "bb").unwrap(), 0);
    drop(conn);
    let conn = crate::open_at(&db).unwrap();
    assert_eq!(refusals(&conn, "a1.png", "a2").unwrap(), 1, "kept across opens");
    assert_eq!(rows(&conn), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One byte limit for picture names (`MAX_NAME_BYTES`), the same where a
/// name is made and where one is checked, counting a drawing's `.png`: a
/// stored picture's own name always passes `valid_name`, however long or
/// wide the original was, and an SVG's name leaves room for its drawing.
#[test]
fn a_stored_pictures_name_always_passes_the_name_check() {
    let d = temp("long-names");
    for name in ["写真".repeat(40), "é".repeat(80), "x".repeat(300), "🙂".repeat(80)] {
        let file = store_image_in(&d, &png(1), "png", Some(&name)).unwrap();
        assert!(file.len() <= MAX_NAME_BYTES, "{} bytes", file.len());
        assert!(path_in(&d, &file).is_some(), "{file}");
    }
    let svg = |n: usize| format!("{}.svg", "s".repeat(n - 4));
    assert!(valid_name(&svg(MAX_NAME_BYTES - 4)).is_ok());
    assert!(valid_name(&format!("{}.png", svg(MAX_NAME_BYTES - 4))).is_ok(), "its drawing's name fits too");
    assert!(valid_name(&svg(MAX_NAME_BYTES - 3)).is_err(), "no room for its drawing");
    assert!(valid_name(&format!("{}.png", "p".repeat(MAX_NAME_BYTES - 4))).is_ok(), "other pictures: the whole limit");
}

/// Links in the pictures folder: one to a file outside is refused, and so
/// is one that leads nowhere (a write would follow it out); one to a
/// picture inside the folder is the same file, and taken.
#[cfg(unix)]
#[test]
fn path_in_refuses_links_that_lead_out_of_the_folder_or_nowhere() {
    let d = temp("links");
    let outside = temp("links-outside");
    std::fs::write(outside.join("secret.png"), png(1)).unwrap();
    std::fs::write(d.join("inside.png"), png(2)).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.png"), d.join("out.png")).unwrap();
    std::os::unix::fs::symlink(outside.join("gone.png"), d.join("dangling.png")).unwrap();
    std::os::unix::fs::symlink(&outside, d.join("dir.png")).unwrap();
    std::os::unix::fs::symlink(d.join("inside.png"), d.join("alias.png")).unwrap();
    assert_eq!(path_in(&d, "out.png"), None, "a link to a file outside");
    assert_eq!(path_in(&d, "dangling.png"), None, "a link that leads nowhere");
    assert_eq!(path_in(&d, "dir.png"), None, "a link to a folder outside");
    assert_eq!(path_in(&d, "alias.png"), Some(d.join("alias.png")), "a link to a picture inside");
    assert_eq!(path_in(&d, "inside.png"), Some(d.join("inside.png")));
    assert_eq!(path_in(&d, "new.png"), Some(d.join("new.png")), "a name not taken yet");
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::remove_dir_all(&outside);
}

/// A refusal repeats a name or extension from outside only quoted, so it
/// can't put a line break or a right-to-left override into the app's
/// sentence.
#[test]
fn a_picture_refusal_quotes_the_name_it_was_given() {
    let odd = "x\u{202E}gnp\nok";
    for e in [ImageError::Format(odd.into()).to_string(), valid_name("a.x\u{202E}gnp").unwrap_err()] {
        assert!(!e.contains('\u{202E}') && !e.contains('\n'), "{e:?}");
        assert!(e.contains("\\u{202e}"), "{e:?}");
    }
    // A line break is refused before the extension is read: no echo.
    assert_eq!(valid_name("a.x\nok").unwrap_err(), "one plain file name");
}

proptest::proptest! {
    /// Whatever the name, one `path_in` takes is one plain file directly
    /// in the folder: never `..`, a root, a drive or a second component.
    #[test]
    fn a_name_path_in_takes_is_one_file_inside_the_folder(name in proptest::prop_oneof![
        ".{0,40}",
        "[./\\\\:a-z]{0,12}",
        "(\\.\\.|/|\\\\|%2e|%2f|a|é|\\x00|:|~|C:){0,8}(\\.png|\\.svg|\\.PNG|)",
    ]) {
        let d = std::env::temp_dir().join("lsa-path-in-props");
        if let Some(p) = path_in(&d, &name) {
            proptest::prop_assert_eq!(p.parent(), Some(d.as_path()));
            proptest::prop_assert_eq!(p.file_name().and_then(|f| f.to_str()), Some(name.as_str()));
            proptest::prop_assert_eq!(p.components().count(), d.components().count() + 1);
            proptest::prop_assert!(matches!(p.components().next_back(), Some(std::path::Component::Normal(_))));
        }
        // A missing file with a valid name is taken (nothing to resolve).
        proptest::prop_assert_eq!(valid_name(&name).is_ok(), path_in(&d, &name).is_some());
    }
}

fn audio_block(id: u64, src: &str) -> Block {
    Block::new(BlockId(id), BlockKind::Audio { src: src.into(), duration_s: 3. })
}

const TINY_M4A: &[u8] = include_bytes!("../testdata/tiny.m4a");

/// Recordings take part in the files' sync (the owner, 2026-12-22): a
/// bare `.m4a` name is a file name, kept in `audio/` beside `assets/`,
/// with its own cap and check. Pictures' rules don't change.
#[test]
fn a_recording_is_a_synced_file_in_audio_with_its_own_cap_and_check() {
    assert!(valid_file_name("0b6f.m4a").is_ok() && valid_file_name("a.png").is_ok());
    for bad in ["a.mp3", "../a.m4a", "x/a.m4a", ".a.m4a", "/abs/a.m4a", ""] {
        assert!(valid_file_name(bad).is_err(), "{bad:?}");
    }
    assert!(valid_name("0b6f.m4a").is_err(), "not a picture name");
    assert_eq!(max_bytes("m4a"), 200 << 20);
    assert_eq!(max_bytes("M4A"), 200 << 20);
    assert_eq!(max_bytes("png"), MAX_BYTES);
    const { assert!(WIFI_ONLY_OVER == 20 << 20 && WIFI_ONLY_OVER < MAX_RECORDING_BYTES) };
    assert_eq!(mime("m4a"), "audio/mp4");
    assert_eq!(check_file_as(TINY_M4A, "m4a"), Ok(()));
    assert_eq!(check_file_as(&png(1), "m4a"), Err(ImageError::NotARecording));
    assert_eq!(check_file_as(TINY_M4A, "png"), Err(ImageError::NotAPicture));
    assert!(is_recording(ext_of("a.M4A")));

    let dir = temp("recordings").canonicalize().unwrap();
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    assert_eq!(dir_for(&conn, "a.m4a"), Some(dir.join("audio")));
    assert_eq!(dir_for(&conn, "a.png"), Some(dir.join("assets")));
    assert_eq!(dir_for(&conn, "a.mp3"), None);
    std::fs::create_dir_all(dir.join("audio")).unwrap();
    std::fs::write(dir.join("audio/here.m4a"), TINY_M4A).unwrap();
    assert_eq!(file_in(&conn, "here.m4a"), Some(dir.join("audio/here.m4a")));
    assert_eq!(file_in(&conn, "../library.db"), None);
}

/// A note's recordings are among its files: by their bare name, an old
/// absolute path's by its file name; one still recording (no file yet) not.
#[test]
fn a_notes_recordings_are_among_its_files() {
    let blocks = vec![
        image_block(1, "a.png"),
        audio_block(2, "new.m4a"),
        audio_block(3, "/Users/someone/Library/x/audio/old.m4a"),
        audio_block(4, ""),
        audio_block(5, "/etc/passwd"),
    ];
    assert_eq!(refs(&blocks), ["a.png", "new.m4a", "old.m4a"]);

    let dir = temp("note-recordings");
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    std::fs::create_dir_all(dir.join("audio")).unwrap();
    std::fs::write(dir.join("audio/new.m4a"), TINY_M4A).unwrap();
    note_refs(&conn, &blocks[1..3]).unwrap();
    let r = rows(&conn);
    assert_eq!(r.iter().map(|x| (x.0.as_str(), x.2)).collect::<Vec<_>>(), [("new.m4a", true), ("old.m4a", false)], "here, and to fetch");
    assert_eq!(r[0].1.as_deref(), Some(sha256_hex(TINY_M4A).as_str()));
}

/// Recordings made before they synced are found once, as the pictures
/// already there were when the table came: hashed, `have` and `pushed`
/// (on the Mac, the hub, they're there already). Hidden files, folders and
/// other files in `audio/` aren't.
#[test]
fn the_recordings_already_in_audio_are_found_once() {
    let dir = temp("audio-scan");
    std::fs::create_dir_all(dir.join("audio/sub.m4a")).unwrap();
    std::fs::write(dir.join("audio/old.m4a"), TINY_M4A).unwrap();
    std::fs::write(dir.join("audio/.hidden.m4a"), TINY_M4A).unwrap();
    std::fs::write(dir.join("audio/notes.txt"), b"x").unwrap();
    // Named .m4a but no recording, or over the cap: never offered, since
    // a hub would refuse them. (The big one is sparse: its size is read
    // first, so it's never read whole.)
    std::fs::write(dir.join("audio/fake.m4a"), png(2)).unwrap();
    std::fs::File::create(dir.join("audio/huge.m4a")).unwrap().set_len(MAX_RECORDING_BYTES + 1).unwrap();
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    assert_eq!(rows(&conn), [("old.m4a".to_string(), Some(sha256_hex(TINY_M4A)), true, true)]);
    // Once: a file that comes later is found through its note, not a scan.
    drop(conn);
    std::fs::write(dir.join("audio/later.m4a"), TINY_M4A).unwrap();
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    assert_eq!(rows(&conn).len(), 1);
    // A library whose table came before recordings synced (his): the
    // scan runs once on its own flag, not only with a new table.
    conn.execute("DELETE FROM meta WHERE key = ?", [AUDIO_SCANNED]).unwrap();
    drop(conn);
    let conn = crate::open_at(&dir.join("library.db")).unwrap();
    assert_eq!(rows(&conn).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["later.m4a", "old.m4a"]);
}
