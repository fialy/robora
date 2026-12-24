//! Packs through the engine: built on one phone, read and imported on
//! another. Every library here is temporary.

use super::*;

fn engine(name: &str) -> Engine {
    let d = std::env::temp_dir().join(format!("lsa-engine-packs-{name}-{}-{}", std::process::id(), learning_skills_store::now_ms()));
    std::fs::create_dir_all(&d).unwrap();
    Engine::open(d.join("library.db").to_string_lossy().into_owned(), "Test phone".into()).unwrap()
}

fn png(w: u32, h: u32, red: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([red, 10, 10]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 80"><rect x="4" y="4" width="72" height="72"/></svg>"#;

fn meta() -> PackMeta {
    PackMeta {
        title: "Fractions".into(),
        description: "Practice with fractions.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        tags: vec!["fractions".into()],
        licence: "CC-BY-4.0".into(),
        author: "Sam".into(),
    }
}

/// "Fractions" with "Halves" under it, a wide photo, a drawing, a link to
/// a note outside, and an email address; and "Outside".
fn author(name: &str) -> (Engine, String) {
    let e = engine(name);
    let outside = e.create_note(None, "Outside".into()).unwrap();
    let root = e.create_note(None, "Fractions".into()).unwrap();
    let halves = e.create_note(Some(root.clone()), "Halves".into()).unwrap();
    let out_slug = e.tree().unwrap().into_iter().find(|r| r.uid == outside).unwrap().slug;
    let half_slug = e.tree().unwrap().into_iter().find(|r| r.uid == halves).unwrap().slug;
    e.set_markdown(root.clone(), format!("Start with [[{half_slug}|Halves]].\n\nSee [[{out_slug}|Outside]].\n\nMail sam@example.org.\n")).unwrap();
    e.add_picture(root.clone(), None, png(1200, 300, 200), "png".into(), Some("wide".into())).unwrap();
    e.add_picture(root.clone(), None, SVG.as_bytes().to_vec(), "svg".into(), Some("drawing".into())).unwrap();
    e.set_markdown(halves, "One of two equal parts.\n".into()).unwrap();
    (e, root)
}

#[test]
fn a_pack_is_built_previewed_read_and_imported_on_another_phone() {
    let (a, root) = author("build");
    let p = a.pack_build(root.clone(), meta()).unwrap();
    // The preview: what will be public, and what won't.
    assert_eq!(p.notes.iter().map(|n| (n.key.as_str(), n.parent_key.as_deref(), n.title.as_str())).collect::<Vec<_>>(), [
        ("p1", None, "Fractions"),
        ("p2", Some("p1"), "Halves")
    ]);
    assert!(p.notes[0].markdown.contains("[[p2|Halves]]"), "{}", p.notes[0].markdown);
    assert!(!p.notes[0].markdown.contains("[[") || !p.notes[0].markdown.contains("Outside]]"), "a link out is text");
    assert_eq!(p.pictures.len(), 2);
    assert_eq!(p.left_out.iter().map(|l| (l.key.as_str(), l.links_out.clone())).collect::<Vec<_>>(), [("p1", vec!["Outside".to_string()])]);
    assert_eq!(p.findings.iter().map(|f| (f.key.as_str(), f.kind.as_str(), f.text.as_str())).collect::<Vec<_>>(), [("p1", "email", "sam@example.org")]);
    assert_eq!(p.meta, meta());
    assert_eq!(p.hash.len(), 64);

    // The downloader reads the same bytes: the same pack.
    let b = engine("build-d");
    let mine = b.create_note(None, "Maths".into()).unwrap();
    let r = b.pack_read(p.zip.clone()).unwrap();
    assert_eq!((r.hash.as_str(), r.notes.clone(), r.meta.clone()), (p.hash.as_str(), p.notes.clone(), p.meta.clone()));
    assert!(r.left_out.is_empty(), "nothing to say about a pack already made");
    assert_eq!(b.tree().unwrap().len(), 1, "reading writes nothing");

    // Imported under one of theirs.
    let got = b.pack_import(p.zip.clone(), Some(mine.clone())).unwrap();
    assert_eq!((got.notes, got.pictures), (2, 2));
    let tree: Vec<(String, u32)> = b.tree().unwrap().into_iter().map(|r| (r.title, r.depth)).collect();
    assert_eq!(tree, [("Maths".to_string(), 0), ("Fractions".into(), 1), ("Halves".into(), 2)]);
    let copy = b.note(got.root_uid.clone()).unwrap();
    // The attribution, in the same words the Mac writes: it's stored text
    // that syncs.
    let today = learning_skills_packs::long_date(learning_skills_store::now());
    let said = format!("Downloaded {today}.");
    assert!(copy.blocks.iter().any(|bl| bl.runs.iter().any(|r| r.text.ends_with(&said))), "the attribution says {said}");
    // Its pictures are here, and wait to go to the hub (the Mac).
    assert_eq!(b.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 2 });
    // The photo shows from its file. The drawing shows as the PNG the hub
    // draws, after a sync (`an_imported_drawing_shows_after_one_round`).
    let shown: Vec<&str> = copy
        .blocks
        .iter()
        .filter_map(|bl| match &bl.kind {
            BlockKindView::Image { src, local_path: Some(_), .. } => Some(src.as_str()),
            _ => None,
        })
        .collect();
    assert!(shown.len() == 1 && shown[0].ends_with(".png"), "{shown:?}");
}

/// The same pack imported again after a sync: its pictures are the ones
/// already here, and stay as the hub has them (nothing to send again).
#[test]
fn a_picture_the_phone_already_has_keeps_its_upload_state() {
    let (a, root) = author("again");
    let zip = a.pack_build(root, meta()).unwrap().zip;
    let b = engine("again-d");
    b.pack_import(zip.clone(), None).unwrap();
    // A sync sent them.
    {
        let s = b.state.lock().unwrap();
        for x in learning_skills_store::assets::to_push(&s.conn).unwrap() {
            learning_skills_store::assets::mark_pushed(&s.conn, &x.name).unwrap();
        }
    }
    assert_eq!(b.asset_status().unwrap().waiting_to_upload, 0);
    let got = b.pack_import(zip, None).unwrap();
    assert_eq!(got.pictures, 2);
    assert_eq!(b.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 0 });
    assert_eq!(b.tree().unwrap().len(), 4, "a second copy of the notes");
}

/// A preview's pictures one at a time: a PNG at most 512 px on its longer
/// side; an SVG as it is (the phone has no SVG renderer of its own).
#[test]
fn a_previews_pictures_come_one_at_a_time_and_small() {
    let (a, root) = author("thumb");
    let p = a.pack_build(root, meta()).unwrap();
    let file = |ext: &str| p.pictures.iter().find(|f| f.file.ends_with(ext)).unwrap().file.clone();
    let t = a.pack_picture(p.zip.clone(), file(".png")).unwrap();
    let img = image::load_from_memory(&t).unwrap();
    assert_eq!((img.width(), img.height()), (512, 128));
    assert_eq!(a.pack_picture(p.zip.clone(), file(".svg")).unwrap(), SVG.as_bytes());
    // Only what the pack lists.
    assert!(matches!(a.pack_picture(p.zip.clone(), "../library.db".into()), Err(EngineError::Other { .. })));
    // A small one stays its size.
    let e = engine("thumb-small");
    let n = e.create_note(None, "Dot".into()).unwrap();
    e.add_picture(n.clone(), None, png(40, 20, 9), "png".into(), None).unwrap();
    let p = e.pack_build(n, meta()).unwrap();
    let img = image::load_from_memory(&e.pack_picture(p.zip, p.pictures[0].file.clone()).unwrap()).unwrap();
    assert_eq!((img.width(), img.height()), (40, 20));
}

#[test]
fn bad_packs_and_missing_notes_are_refused_and_nothing_is_written() {
    let (a, root) = author("bad");
    assert!(matches!(a.pack_build("no-such-note".into(), meta()), Err(EngineError::NotFound)));
    let mut wrong = meta();
    wrong.subject = "astrology".into();
    assert!(matches!(a.pack_build(root.clone(), wrong), Err(EngineError::Other { .. })));
    let mut zip = a.pack_build(root, meta()).unwrap().zip;

    let b = engine("bad-d");
    let assets = b.state.lock().unwrap().assets.clone();
    assert!(matches!(b.pack_read(b"PK\x03\x04 nope".to_vec()), Err(EngineError::Other { .. })));
    assert!(matches!(b.pack_import(zip.clone(), Some("no-such-note".into())), Err(EngineError::NotFound)));
    let n = zip.len();
    zip[n / 2] ^= 0xff;
    assert!(b.pack_import(zip, None).is_err());
    assert!(b.tree().unwrap().is_empty());
    assert!(!assets.exists() || std::fs::read_dir(&assets).unwrap().next().is_none(), "a picture was written");
    assert_eq!(b.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 0 });
}

#[test]
fn the_subjects_and_licences_to_choose_from() {
    assert_eq!(pack_subjects().first().map(String::as_str), Some("maths"));
    assert!(pack_subjects().contains(&"other".to_string()));
    let l = pack_licences();
    assert!(l.iter().any(|l| l.id == "CC-BY-4.0" && !l.name.is_empty()));
    assert_eq!(l.len(), learning_skills_packs::LICENCES.len());
}

/// An imported pack's drawing (an SVG) shows on the phone after one sync
/// round on Wi-Fi: it goes up, and the hub's drawing of it comes down.
/// Another round asks for no picture.
#[test]
fn an_imported_drawing_shows_after_one_round() {
    let (a, root) = author("drawing");
    let zip = a.pack_build(root, meta()).unwrap().zip;
    let hub = learning_skills_hub::testing::fake_hub("lib-packs");
    let b = engine("drawing-d");
    b.with(|s| Ok(learning_skills_store::log::enable_sync(&s.conn, Some("lib-packs"))?)).unwrap();
    let t = learning_skills_hub::testing::FakeTransport::new(hub);
    let got = b.pack_import(zip, None).unwrap();
    let shown = |b: &Engine| -> Vec<bool> {
        b.note(got.root_uid.clone())
            .unwrap()
            .blocks
            .iter()
            .filter_map(|bl| match &bl.kind {
                BlockKindView::Image { local_path, .. } => Some(local_path.is_some()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(shown(&b), [true, false], "the drawing waits for the hub");
    let r = b.sync_via(&t, true, 800).unwrap();
    assert_eq!(r.pictures_up, 2, "{r:?}");
    assert_eq!(shown(&b), [true, true]);
    assert_eq!(b.asset_status().unwrap(), AssetStatus { missing: 0, waiting_to_upload: 0 });
    let calls = *t.asset_calls.borrow();
    b.sync_via(&t, true, 800).unwrap();
    assert_eq!(*t.asset_calls.borrow(), calls, "nothing more to ask");
}

/// A pack made elsewhere, of one note showing `svgs` (as the server's
/// tests make one): what a phone could download.
fn made_elsewhere(svgs: &[Vec<u8>]) -> Vec<u8> {
    use learning_skills_packs::{Manifest, NoteEntry, Pack, PictureEntry, picture_file};
    let files: Vec<String> = svgs.iter().map(|b| picture_file(b, "svg")).collect();
    let pictures = svgs.iter().zip(&files).map(|(b, f)| PictureEntry { file: f.clone(), sha256: learning_skills_store::assets::sha256_hex(b), bytes: b.len() as u64 }).collect();
    let note = files.iter().map(|f| format!("![](pictures/{f})\n\n")).collect::<String>();
    let mut p = Pack { manifest: Manifest { format: 1, meta: meta().into(), notes: vec![NoteEntry { file: "0001.md".into(), key: "p1".into(), parent: None, title: "Shapes".into() }], pictures, sha256: String::new() }, notes: vec![note], pictures: svgs.to_vec() };
    p.seal();
    p.to_zip().unwrap()
}

/// A drawing with a script is still a picture here (added, and kept as
/// it synced), but not in a pack: refused at build, read, preview and
/// import, and nothing is written. One that only draws goes through.
#[test]
fn a_drawing_with_a_script_is_a_picture_but_never_in_a_pack() {
    let scripted = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><script>alert(1)</script><rect width="5" height="5"/></svg>"#.to_vec();
    let a = engine("scripted");
    let root = a.create_note(None, "Shapes".into()).unwrap();
    a.add_picture(root.clone(), None, scripted.clone(), "svg".into(), Some("drawing".into())).expect("still a picture");
    assert!(matches!(a.pack_build(root, meta()), Err(EngineError::Other { .. })), "built into a pack");

    let zip = made_elsewhere(&[SVG.as_bytes().to_vec(), scripted.clone()]);
    let b = engine("scripted-d");
    let assets = b.state.lock().unwrap().assets.clone();
    assert!(matches!(b.pack_read(zip.clone()), Err(EngineError::Other { .. })), "read");
    let file = learning_skills_packs::picture_file(&scripted, "svg");
    assert!(b.pack_picture(zip.clone(), file).is_err(), "shown in a preview");
    assert!(b.pack_import(zip, None).is_err(), "imported");
    assert!(b.tree().unwrap().is_empty());
    assert!(!assets.exists() || std::fs::read_dir(&assets).unwrap().next().is_none(), "a picture was written");

    let fine = made_elsewhere(&[SVG.as_bytes().to_vec()]);
    b.pack_read(fine.clone()).unwrap();
    b.pack_picture(fine.clone(), learning_skills_packs::picture_file(SVG.as_bytes(), "svg")).unwrap();
    b.pack_import(fine, None).unwrap();
}
