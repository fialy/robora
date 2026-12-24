use super::*;

struct T(PathBuf);

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An `assets/` folder with `files/` holding `files`.
fn assets(files: &[(&str, &[u8])]) -> T {
    let d = std::env::temp_dir().join(format!("lsa-files-{}-{}", std::process::id(), uuid::Uuid::new_v4())).join("assets");
    std::fs::create_dir_all(d.join(DIR)).unwrap();
    for (n, b) in files {
        std::fs::write(d.join(DIR).join(n), b).unwrap();
    }
    T(d)
}

const MP4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0";

#[test]
fn allowed_kinds_open_in_the_default_app_when_their_content_agrees() {
    let t = assets(&[("a.pdf", b"%PDF-1.7 x"), ("b.mov", MP4), ("c.m4a", MP4), ("d.png", b"\x89PNG\r\n\x1a\n....")]);
    for n in ["a.pdf", "b.mov", "c.m4a", "d.png"] {
        assert!(matches!(open(&t.0, n), Open::Default(p) if p.ends_with(n)), "{n}");
    }
}

#[test]
fn text_and_code_open_in_the_text_editor_never_run() {
    let t = assets(&[("notes.txt", b"hello"), ("init.lua", b"os.execute('x')\n")]);
    assert!(matches!(open(&t.0, "notes.txt"), Open::TextEditor(_)));
    assert!(matches!(open(&t.0, "init.lua"), Open::TextEditor(_)), "a script is text to read, not to run");
}

#[test]
fn content_that_isnt_its_name_or_a_kind_not_allowed_is_finder_only() {
    let t = assets(&[("fake.pdf", b"#!/bin/sh\nrm -rf ~\n"), ("tool.app", b"x"), ("run.command", b"#!/bin/sh"), ("bin.txt", b"\0\x01\x02"), ("song.opus", b"OggS....")]);
    for n in ["fake.pdf", "tool.app", "run.command", "bin.txt", "song.opus"] {
        assert!(matches!(open(&t.0, n), Open::FinderOnly(_)), "{n}");
    }
}

#[test]
fn a_name_with_a_folder_or_a_link_out_is_refused() {
    let t = assets(&[("ok.pdf", b"%PDF-")]);
    let outside = t.0.parent().unwrap().join("secret.pdf");
    std::fs::write(&outside, b"%PDF-").unwrap();
    std::os::unix::fs::symlink(&outside, t.0.join(DIR).join("link.pdf")).unwrap();
    for n in ["../secret.pdf", "/etc/passwd", "a/b.pdf", ".hidden.pdf", "", "x\n.pdf", "..", "link.pdf", "none.pdf"] {
        assert!(matches!(open(&t.0, n), Open::Refused(_)), "{n:?}");
    }
    assert!(matches!(open(&t.0, "ok.pdf"), Open::Default(_)));
}

/// Checked at each open: a file swapped for another kind since is
/// treated as what it is now.
#[test]
fn the_check_is_made_at_open_time() {
    let t = assets(&[("a.pdf", b"%PDF-")]);
    assert!(matches!(open(&t.0, "a.pdf"), Open::Default(_)));
    std::fs::write(t.0.join(DIR).join("a.pdf"), b"\xCA\xFE\xBA\xBE").unwrap();
    assert!(matches!(open(&t.0, "a.pdf"), Open::FinderOnly(_)));
    std::fs::remove_file(t.0.join(DIR).join("a.pdf")).unwrap();
    assert!(matches!(open(&t.0, "a.pdf"), Open::Refused(_)));
}

#[test]
fn sizes_and_kind_words() {
    assert_eq!(size_text(12), "12 bytes");
    assert_eq!(size_text(1), "1 byte");
    assert_eq!(size_text(2048), "2 KB");
    assert_eq!(size_text(5 * 1_048_576 + 200_000), "5.2 MB");
    assert_eq!(kind_word("x.PDF"), "PDF");
    assert_eq!(kind_word("x.mov"), "Video");
    assert_eq!(kind_word("x.lua"), "Code");
    assert_eq!(kind_word("x"), "File");
}

// ---- file sync (file-sync.md, step 1) ----

const PDF: &[u8] = b"%PDF-1.7\nsome pages";

/// A bare name for `bytes`: its hash's first 8 hex, then `rest`.
fn named(bytes: &[u8], rest: &str) -> String {
    format!("{}-{rest}", &crate::assets::sha256_hex(bytes)[..8])
}

#[test]
fn a_wire_name_is_files_slash_and_a_bare_name() {
    assert_eq!(from_wire("files/ab12cd34-notes.pdf"), Some("ab12cd34-notes.pdf"));
    assert_eq!(from_wire("ab12cd34-notes.pdf"), None, "a picture's name");
    assert_eq!(from_wire("files/"), None);
    assert_eq!(from_wire("files/a/b.pdf"), Some("a/b.pdf"), "stripped only: check_upload refuses it");
}

#[test]
fn an_upload_with_its_hash_its_kind_and_agreeing_content_passes() {
    assert_eq!(check_upload(&named(PDF, "notes.pdf"), PDF), Ok(()));
    assert_eq!(check_upload(&named(MP4, "talk.MOV"), MP4), Ok(()));
    let text = b"print('hi')\n";
    assert_eq!(check_upload(&named(text, "tool.lua"), text), Ok(()));
}

#[test]
fn an_upload_is_refused_for_its_name_kind_size_content_or_hash() {
    let script = b"#!/bin/sh\nrm -rf ~\n";
    let cases: Vec<(String, &[u8], &str)> = vec![
        (named(PDF, "../x.pdf"), PDF, "a folder in the name"),
        (format!(".{}", named(PDF, "x.pdf")), PDF, "a leading dot"),
        (named(script, "run.sh"), script, "not an allowed kind"),
        (named(script, "run"), script, "no extension"),
        (named(script, "fake.pdf"), script, "a script named .pdf"),
        (named(PDF, "notes.txt"), PDF, "a PDF named .txt"),
        ("00000000-notes.pdf".to_string(), PDF, "another file's hash"),
        (format!("{}notes.pdf", &crate::assets::sha256_hex(PDF)[..8]), PDF, "no dash after the hash"),
        ("notes.pdf".to_string(), PDF, "no hash at all"),
    ];
    for (name, bytes, why) in cases {
        assert!(check_upload(&name, bytes).is_err(), "{why}: {name} passed");
    }
    let big = [b"%PDF-1.7\n".as_slice(), &vec![b'x'; MAX_BYTES]].concat();
    assert!(check_upload(&named(&big, "big.pdf"), &big).is_err(), "over 50 MB");
    let just = [b"%PDF-1.7\n".as_slice(), &vec![b'x'; MAX_BYTES - 9]].concat();
    assert_eq!(just.len(), MAX_BYTES);
    assert_eq!(check_upload(&named(&just, "just.pdf"), &just), Ok(()), "exactly 50 MB");
}

#[test]
fn a_new_files_place_is_inside_assets_files_made_if_missing() {
    let t = assets(&[]);
    std::fs::remove_dir(t.0.join(DIR)).unwrap();
    let p = dest_in(&t.0, "ab12cd34-notes.pdf").expect("a place");
    assert!(t.0.join(DIR).is_dir(), "files/ made");
    assert_eq!(p, t.0.join(DIR).canonicalize().unwrap().join("ab12cd34-notes.pdf"));
    for bad in ["../x.pdf", ".x.pdf", "a/b.pdf", ""] {
        assert_eq!(dest_in(&t.0, bad), None, "{bad:?}");
    }
}

#[test]
fn no_place_when_files_is_not_a_folder_or_is_a_link() {
    let t = assets(&[]);
    std::fs::remove_dir(t.0.join(DIR)).unwrap();
    std::fs::write(t.0.join(DIR), b"a file").unwrap();
    assert_eq!(dest_in(&t.0, "ab12cd34-notes.pdf"), None, "files is a file");
    std::fs::remove_file(t.0.join(DIR)).unwrap();
    let outside = t.0.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, t.0.join(DIR)).unwrap();
    assert_eq!(dest_in(&t.0, "ab12cd34-notes.pdf"), None, "files is a link out");
}

/// A library database in its own folder, so it has an `assets/`.
fn library() -> (T, rusqlite::Connection) {
    let t = assets(&[]);
    let conn = crate::open_at(&t.0.parent().unwrap().join("library.db")).unwrap();
    (t, conn)
}

#[test]
fn added_files_are_named_by_hash_stored_whole_and_wait_to_go() {
    let (t, conn) = library();
    let name = add(&conn, PDF, "Week 3: cells/notes.pdf").unwrap();
    assert_eq!(name, named(PDF, "Week 3- cells-notes.pdf"));
    assert_eq!(check_upload(&name, PDF), Ok(()), "add's names pass the wire's check");
    assert_eq!(std::fs::read(t.0.join(DIR).join(&name)).unwrap(), PDF);
    let row = crate::assets::get(&conn, &format!("{WIRE_PREFIX}{name}")).unwrap().expect("a row");
    assert!(row.have && !row.pushed);
    assert_eq!(row.size, Some(PDF.len() as i64));
    // The same bytes again: the same file, nothing new.
    assert_eq!(add(&conn, PDF, "Week 3: cells/notes.pdf").unwrap(), name);
    assert_eq!(std::fs::read_dir(t.0.join(DIR)).unwrap().count(), 1, "no temp file left, no copy");
    // A name with nothing left but its extension.
    let other = b"%PDF-1.4 other";
    assert_eq!(add(&conn, other, ".pdf").unwrap(), named(other, "file.pdf"));
}

#[test]
fn add_refuses_what_the_wire_would_refuse_and_writes_nothing() {
    let (t, conn) = library();
    assert!(add(&conn, b"#!/bin/sh\n", "fake.pdf").is_err(), "content");
    assert!(add(&conn, b"MZ\x90\0", "tool.exe").is_err(), "kind");
    assert_eq!(std::fs::read_dir(t.0.join(DIR)).unwrap().count(), 0);
    let rows: i64 = conn.query_row("SELECT count(*) FROM assets", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn refs_gives_file_blocks_on_the_wire_children_included_each_once() {
    use learning_skills_core::block::{Block, BlockId, BlockKind};
    let file = |p: &str| Block::new(BlockId(1), BlockKind::File { path: p.into(), name: "Shown".into() });
    let mut parent = file("ab12cd34-a.pdf");
    parent.children = vec![file("ab12cd34-b.mov"), file("ab12cd34-a.pdf"), file("../evil.pdf")];
    let blocks = vec![parent, Block::new(BlockId(2), BlockKind::Image { src: "pic.png".into(), alt: None, width: None })];
    assert_eq!(refs(&blocks), ["files/ab12cd34-a.pdf", "files/ab12cd34-b.mov"]);
}
