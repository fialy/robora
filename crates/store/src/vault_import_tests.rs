//! The vault import on a made-up vault in a temp folder (never the real
//! one) and a library of its own.

use super::*;
use learning_skills_core::text::Marks;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};

struct T {
    root: PathBuf,
    vault: PathBuf,
    conn: Connection,
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn png(c: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([c, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A vault with `files` (vault path, bytes), and a library folder with
/// its assets table.
fn setup(files: &[(&str, Vec<u8>)]) -> T {
    let root = std::env::temp_dir().join(format!("lsa-vault-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
    let vault = root.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    for (p, bytes) in files {
        let p = vault.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    // The vault's own note names what the library's notes name (the old
    // import copied them): the made-up notes below each say which.
    let named: String = files.iter().filter(|(p, _)| !p.contains("lone")).map(|(p, _)| format!("![[{p}]]\n")).collect();
    std::fs::write(vault.join("A note.md"), format!("# A note\n{named}")).unwrap();
    std::fs::create_dir_all(root.join("lib")).unwrap();
    let conn = crate::open_at(&root.join("lib").join("library.db")).unwrap();
    T { root, vault, conn }
}

fn para(id: u64, text: &str) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain(text);
    b
}

fn note(lib: &mut Library, title: &str, blocks: Vec<Block>) -> DocId {
    let id = lib.create_note(title, None).unwrap();
    lib.get_mut(id).unwrap().blocks = blocks;
    id
}

/// A fake recorder folder: `src` is the file's name, length 2 s.
fn audio(log: &mut Vec<PathBuf>) -> impl FnMut(&Path) -> Result<(String, f32), String> + '_ {
    move |p: &Path| {
        log.push(p.to_path_buf());
        Ok((format!("/rec/{}", p.file_name().unwrap().to_string_lossy()), 2.0))
    }
}

fn run(t: &T, lib: &mut Library, opts: &Options) -> Report {
    let vault = Vault::scan(&t.vault).unwrap();
    let mut log = Vec::new();
    import(&t.conn, lib, &vault, opts, &mut audio(&mut log))
}

fn kinds(lib: &Library, id: DocId) -> Vec<(BlockKind, String)> {
    lib.get(id).unwrap().blocks.iter().map(|b| (b.kind.clone(), b.text.text.clone())).collect()
}

fn image_src(k: &BlockKind) -> Option<&str> {
    if let BlockKind::Image { src, .. } = k { Some(src) } else { None }
}

#[test]
fn an_embed_alone_becomes_the_picture_in_its_place() {
    let t = setup(&[("media/cat.png", png(1))]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(7, "![[cat.png]]"), para(8, "after")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 1);
    let blocks = &lib.get(n).unwrap().blocks;
    assert_eq!(blocks.len(), 2, "in place, nothing added");
    assert_eq!(blocks[0].id, BlockId(7), "the block keeps its id");
    let src = image_src(&blocks[0].kind).expect("an Image block").to_string();
    assert!(src.ends_with("-cat.png"), "{src}");
    let dir = t.root.join("lib").join("assets");
    assert_eq!(std::fs::read(dir.join(&src)).unwrap(), png(1), "the bytes stored in assets/");
    let a = crate::assets::get(&t.conn, &src).unwrap().unwrap();
    assert!(a.have && !a.pushed, "a row that goes to the hub");
    assert_eq!(r.notes, vec![n]);
}

#[test]
fn an_embed_in_text_goes_after_it_and_the_text_stays() {
    let t = setup(&[("a/b/dog.jpg", std::fs::read_to_string("/dev/null").map(|_| Vec::new()).unwrap())]);
    // A real JPEG.
    let mut jpg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([9, 9, 9])).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
    std::fs::write(t.vault.join("a/b/dog.jpg"), jpg.into_inner()).unwrap();
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "Look: ![[b/dog.jpg|300]] and more")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 1, "{r:?}");
    let k = kinds(&lib, n);
    assert_eq!(k[0], (BlockKind::Text, "Look:  and more".into()), "only the embed comes out");
    assert!(image_src(&k[1].0).is_some(), "the picture right after it");
}

#[test]
fn run_twice_changes_nothing_more() {
    let t = setup(&[("cat.png", png(1)), ("voice.m4a", b"ftypM4A ".to_vec())]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![[cat.png]] x ![[voice.m4a]]"), para(2, "![[gone.png]]")]);
    let first = run(&t, &mut lib, &Options::default());
    assert_eq!((first.pictures, first.recordings, first.not_brought.len()), (1, 1, 1));
    let after_one = lib.get(n).unwrap().clone();
    let assets_one: i64 = t.conn.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0)).unwrap();
    let second = run(&t, &mut lib, &Options::default());
    assert_eq!((second.pictures, second.recordings), (0, 0), "nothing more brought");
    assert!(second.notes.is_empty(), "no note changed");
    assert_eq!(lib.get(n).unwrap(), &after_one);
    let assets_two: i64 = t.conn.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0)).unwrap();
    assert_eq!(assets_one, assets_two);
    assert_eq!(second.not_brought.len(), 1, "the missing one is listed again, still text");
}

#[test]
fn the_same_picture_twice_is_stored_once() {
    let t = setup(&[("x/cat.png", png(4)), ("y/copy.png", png(4))]);
    let mut lib = Library::new();
    let a = note(&mut lib, "SYNC TEST A", vec![para(1, "![[cat.png]]")]);
    let b = note(&mut lib, "SYNC TEST B", vec![para(1, "![[copy.png]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 2);
    let sa = image_src(&kinds(&lib, a)[0].0).unwrap().to_string();
    let sb = image_src(&kinds(&lib, b)[0].0).unwrap().to_string();
    assert_eq!(sa, sb, "the same bytes: one asset, found by its hash");
    let n: i64 = t.conn.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn ambiguous_and_missing_are_listed_with_their_note_and_left_as_text() {
    let t = setup(&[("one/same.png", png(1)), ("two/same.png", png(2))]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![[same.png]] ![[none.jpeg]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 0);
    assert_eq!(
        r.not_brought,
        vec![
            NotBrought { note: Some(n), target: "same.png".into(), why: Why::Ambiguous(2) },
            NotBrought { note: Some(n), target: "none.jpeg".into(), why: Why::Missing },
        ]
    );
    assert_eq!(kinds(&lib, n)[0].1, "![[same.png]] ![[none.jpeg]]", "untouched");
    assert!(r.notes.is_empty());
}

#[test]
fn an_exact_path_settles_a_name_found_twice() {
    let t = setup(&[("one/same.png", png(1)), ("two/same.png", png(2))]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![[two/same.png]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 1);
    let src = image_src(&kinds(&lib, n)[0].0).unwrap().to_string();
    assert_eq!(std::fs::read(t.root.join("lib/assets").join(src)).unwrap(), png(2));
}

#[test]
fn a_canvas_becomes_plain_text_and_is_no_failure() {
    let t = setup(&[("board.canvas", b"{}".to_vec())]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "See ![[board.canvas]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!((r.canvases, r.not_brought.len()), (1, 0));
    assert_eq!(kinds(&lib, n)[0].1, format!("See board.canvas {CANVAS_TEXT}"));
    assert_eq!(run(&t, &mut lib, &Options::default()).canvases, 0, "and once only");
}

#[test]
fn recordings_become_audio_blocks_and_link_marks_too() {
    let t = setup(&[("rec/voice.m4a", b"ftypM4A ".to_vec()), ("rec/talk.m4a", b"ftypM4A x".to_vec())]);
    let mut lib = Library::new();
    let mut linked = para(2, "my talk");
    linked.text.update_marks(0..7, |m: &mut Marks| m.link = Some("rec/talk.m4a".into()));
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "[voice](rec/voice.m4a)"), linked]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.recordings, 2, "{r:?}");
    let k = kinds(&lib, n);
    assert_eq!(k[0].0, BlockKind::Audio { src: "/rec/voice.m4a".into(), duration_s: 2.0 }, "the link alone: in its place");
    assert_eq!(k[1], (BlockKind::Text, "my talk".into()), "the text of a link mark stays");
    assert!(lib.get(n).unwrap().blocks[1].text.spans().all(|(_, m)| m.link.is_none()), "its dead link gone");
    assert_eq!(k[2].0, BlockKind::Audio { src: "/rec/talk.m4a".into(), duration_s: 2.0 });
}

/// PDF, video, text and lua references become File blocks: each file in
/// `assets/files/` under its hash-led name, with a row to go to the hub.
/// mp3 and wav wait (the files don't take them), and opus is a switch. A
/// file that isn't what its name says is refused, and its text stays.
#[test]
fn files_become_file_blocks_and_opus_is_a_switch() {
    let pdf = b"%PDF-1.4 made-up".to_vec();
    let mov = b"\0\0\0\x14ftypqt  \0\0\0\0".to_vec();
    let t = setup(&[
        ("doc.pdf", pdf.clone()),
        ("clip.mov", mov.clone()),
        ("notes.txt", b"made-up words\n".to_vec()),
        ("init.lua", b"print('made-up')\n".to_vec()),
        ("song.mp3", b"ID3 made-up".to_vec()),
        ("song.opus", b"OggS".to_vec()),
        ("run.pdf", b"#!/bin/sh\n".to_vec()),
    ]);
    let mut lib = Library::new();
    let text = "![[doc.pdf]] [[clip.mov]] ![[notes.txt]] [[init.lua]] ![[song.mp3]] ![[song.opus]] ![[run.pdf]]";
    let n = note(&mut lib, "SYNC TEST", vec![para(1, text)]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!((r.files, r.waiting, r.recordings), (4, 2, 0), "{r:?}");
    assert_eq!(r.not_brought.len(), 1, "{r:?}");
    assert_eq!(r.not_brought[0].target, "run.pdf");
    assert!(matches!(&r.not_brought[0].why, Why::Refused(w) if w.contains("isn\u{2019}t") || w.contains("isn't")), "{r:?}");
    let k = kinds(&lib, n);
    assert_eq!(k[0], (BlockKind::Text, "![[song.mp3]] ![[song.opus]] ![[run.pdf]]".into()), "what stays, stays");
    let files_dir = t.root.join("lib/assets/files");
    for (at, (name, bytes)) in [("doc.pdf", &pdf), ("clip.mov", &mov)].into_iter().enumerate() {
        let BlockKind::File { path, name: shown } = &k[at + 1].0 else { panic!("{:?}", k[at + 1]) };
        assert_eq!(shown, name);
        assert_eq!(path, &format!("{}-{name}", &assets::sha256_hex(bytes)[..8]));
        assert_eq!(&std::fs::read(files_dir.join(path)).unwrap(), bytes);
        let row = assets::get(&t.conn, &format!("files/{path}")).unwrap().expect("a row");
        assert_eq!((row.have, row.pushed), (true, false), "to go to the hub");
    }
    assert!(matches!(&k[3].0, BlockKind::File { name, .. } if name == "notes.txt"));
    assert!(matches!(&k[4].0, BlockKind::File { name, .. } if name == "init.lua"));
    let r = run(&t, &mut lib, &Options { opus: Opus::Audio, ..Options::default() });
    assert_eq!((r.files, r.waiting, r.recordings), (0, 1, 1), "opus through the recorder; {r:?}");
}

#[test]
fn web_links_and_code_are_left_alone() {
    let t = setup(&[("cat.png", png(1))]);
    let mut lib = Library::new();
    let mut code = Block::new(BlockId(2), BlockKind::Code { lang: None });
    code.text = RichText::plain("![[cat.png]]");
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![w](https://x.test/cat.png) [p](http://x.test/a.pdf)"), code]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r, Report::default());
    assert_eq!(kinds(&lib, n)[1].1, "![[cat.png]]");
}

/// A link in the vault to a file outside it is never read.
#[test]
fn a_link_out_of_the_vault_is_never_followed() {
    let t = setup(&[]);
    let outside = t.root.join("outside.png");
    std::fs::write(&outside, png(1)).unwrap();
    std::os::unix::fs::symlink(&outside, t.vault.join("cat.png")).unwrap();
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![[cat.png]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.pictures, 0);
    assert_eq!(r.not_brought, vec![NotBrought { note: Some(n), target: "cat.png".into(), why: Why::Missing }], "the link isn't a vault file");
}

#[test]
fn a_file_that_isnt_a_picture_is_listed_not_stored() {
    let t = setup(&[("fake.png", b"not a png".to_vec())]);
    let mut lib = Library::new();
    let n = note(&mut lib, "SYNC TEST", vec![para(1, "![[fake.png]]")]);
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.not_brought.len(), 1);
    assert!(matches!(r.not_brought[0].why, Why::Refused(_)));
    assert_eq!(kinds(&lib, n)[0].1, "![[fake.png]]");
}

/// His answer to question 2: the files no note names, copied unchanged
/// with their folders into a plain folder; not assets, no note.
#[test]
fn the_files_no_note_names_are_copied_to_a_folder_of_their_own() {
    let t = setup(&[
        ("named.png", png(1)),
        ("one/lone.png", png(2)),
        ("two/lone.png", png(3)),
        ("doc.pdf", b"%PDF-1.4".to_vec()),
        ("board.canvas", b"{}".to_vec()),
    ]);
    let mut lib = Library::new();
    note(&mut lib, "SYNC TEST", vec![para(1, "![[named.png]] ![[doc.pdf]]")]);
    let before = lib.len();
    let r = run(&t, &mut lib, &Options::default());
    assert_eq!(r.unnamed_copied, 0, "off: left in the vault");
    let to = t.root.join("lib").join("from-old-vault");
    assert!(!to.exists());
    let opts = Options { unnamed_to: Some(to.clone()), ..Options::default() };
    let r = run(&t, &mut lib, &opts);
    assert_eq!(r.unnamed_copied, 2, "the two lone pictures; named.png and doc.pdf are named, the canvas stays out: {r:?}");
    assert_eq!(std::fs::read(to.join("one/lone.png")).unwrap(), png(2), "names and folders kept, so nothing overwrites");
    assert_eq!(std::fs::read(to.join("two/lone.png")).unwrap(), png(3));
    assert!(!to.join("board.canvas").exists() && !to.join("named.png").exists() && !to.join("doc.pdf").exists());
    assert_eq!(lib.len(), before, "no note made");
    let assets: i64 = t.conn.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0)).unwrap();
    assert_eq!(assets, 2, "only the named picture and the named PDF (a File block's file) are assets");
    let r = run(&t, &mut lib, &opts);
    assert_eq!((r.unnamed_copied, r.not_brought.len()), (0, 0), "run again: already there, nothing copied");
    // A different file in its place is never overwritten.
    std::fs::write(to.join("one/lone.png"), b"his own").unwrap();
    let r = run(&t, &mut lib, &opts);
    assert_eq!(r.not_brought.len(), 1);
    assert_eq!(std::fs::read(to.join("one/lone.png")).unwrap(), b"his own");
}

#[test]
fn resolve_follows_obsidians_order() {
    let t = setup(&[("a/x.png", png(1)), ("b/x.png", png(2)), ("b/c/y%z.png", png(3))]);
    let v = Vault::scan(&t.vault).unwrap();
    assert!(matches!(v.resolve("a/x.png"), Found::One(_)), "exact");
    assert!(matches!(v.resolve("A/X.PNG"), Found::One(_)), "any case");
    assert_eq!(v.resolve("x.png"), Found::Ambiguous(2));
    assert!(matches!(v.resolve("c/y%25z.png"), Found::One(_)), "decoded, by the path's end");
    assert_eq!(v.resolve("nope.png"), Found::Missing);
    assert_eq!(v.len(), 3, "the Markdown isn't a file to bring");
}

#[test]
fn reading_the_vault_never_changes_it() {
    let t = setup(&[("cat.png", png(1))]);
    let before: Vec<_> = std::fs::read_dir(&t.vault).unwrap().map(|e| e.unwrap().path()).collect();
    let meta = std::fs::metadata(t.vault.join("cat.png")).unwrap().modified().unwrap();
    let mut lib = Library::new();
    note(&mut lib, "SYNC TEST", vec![para(1, "![[cat.png]]")]);
    run(&t, &mut lib, &Options::default());
    let after: Vec<_> = std::fs::read_dir(&t.vault).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(before, after);
    assert_eq!(std::fs::metadata(t.vault.join("cat.png")).unwrap().modified().unwrap(), meta);
    assert_eq!(std::fs::read(t.vault.join("cat.png")).unwrap(), png(1));
}

/// A folder inside the copy that's a link: nothing is made or copied
/// through it, and it's listed.
#[test]
fn a_linked_folder_in_the_copy_is_never_written_through() {
    let t = setup(&[("one/deep/lone.png", png(2))]);
    let to = t.root.join("lib").join("from-old-vault");
    let elsewhere = t.root.join("elsewhere");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, to.join("one")).unwrap();
    let mut lib = Library::new();
    let r = run(&t, &mut lib, &Options { unnamed_to: Some(to.clone()), ..Options::default() });
    assert_eq!(r.unnamed_copied, 0);
    assert_eq!(r.not_brought.len(), 1, "{r:?}");
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "no folder made through the link");
}
