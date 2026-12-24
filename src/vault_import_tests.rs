//! The old vault brought into a test's own library, from a made-up vault
//! in a temp folder (never the real one), and what Settings shows after.

use super::*;
use gpui::TestAppContext;
use learning_skills_core::{Block, BlockId, BlockKind, RichText};

fn png(c: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([c, 30, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A made-up vault next to the test's data folder: a note naming
/// `named.png`, and `lone.png` no note names.
fn vault(dir: &crate::persistence::TestDir) -> PathBuf {
    let v = dir.0.with_extension("vault");
    let _ = std::fs::remove_dir_all(&v);
    std::fs::create_dir_all(v.join("media")).unwrap();
    std::fs::write(v.join("media/named.png"), png(1)).unwrap();
    std::fs::write(v.join("media/lone.png"), png(2)).unwrap();
    std::fs::write(v.join("A.md"), "![[named.png]]\n").unwrap();
    v
}

#[test]
fn a_made_up_vault_comes_into_the_library_and_is_saved() {
    let dir = crate::persistence::TestDir::new("vault-import-run");
    let v = vault(&dir);
    let mut lib = crate::persistence::open_library().unwrap();
    let n = lib.create_note("SYNC TEST vault", None).unwrap();
    let mut b = Block::new(BlockId(77), BlockKind::Text);
    b.text = RichText::plain("![[named.png]] ![[gone.png]]");
    lib.get_mut(n).unwrap().blocks = vec![b];
    crate::persistence::save_changes(&mut lib);

    let r = run(&mut lib, &v).unwrap();
    assert_eq!((r.pictures, r.unnamed_copied, r.not_brought.len()), (1, 1, 1), "{r:?}");

    // On disk: the reopened library has the picture, stored in assets/.
    let again = crate::persistence::open_library().unwrap();
    let blocks = &again.get(n).unwrap().blocks;
    let src = blocks.iter().find_map(|b| if let BlockKind::Image { src, .. } = &b.kind { Some(src.clone()) } else { None }).expect("an Image block, saved");
    assert!(crate::persistence::assets_dir().join(&src).is_file());
    assert_eq!(std::fs::read(folder().join("media/lone.png")).unwrap(), png(2), "the unnamed file, copied as it was");
    assert_eq!(left(), vec![Left { note: Some(n.0), target: "gone.png".into(), why: "No such file in the vault".into() }]);
    let _ = std::fs::remove_dir_all(&v);
}

/// Settings › About: the folder's line and the list, with the note's
/// title; neither before a run.
#[gpui::test]
fn about_shows_the_old_vaults_folder_and_what_didnt_come(cx: &mut TestAppContext) {
    let (dir, ws, a, cx) = crate::leader_keys_tests::open(cx, "vault-import-about");
    let about = |ws: &gpui::Entity<crate::app::Workspace>, cx: &mut gpui::VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::About), window, cx));
        cx.run_until_parked();
    };
    about(&ws, cx);
    assert!(cx.debug_bounds("about-old-vault").is_none(), "no folder yet");
    assert!(cx.debug_bounds("about-not-brought").is_none());
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::close_settings(ws, window, cx));

    std::fs::create_dir_all(folder()).unwrap();
    keep_left(&[NotBrought { note: Some(a), target: "gone.png".into(), why: Why::Missing }]);
    about(&ws, cx);
    assert!(cx.debug_bounds("show-old-vault").is_some(), "Show in Finder");
    assert!(cx.debug_bounds("not-brought-0").is_some());
    let title = ws.read_with(cx, |ws, cx| ws.lib(cx).get(a).unwrap().title.text.clone());
    let shown = crate::vault_import::left();
    assert_eq!(shown.len(), 1);
    let lines = ws.read_with(cx, |ws, cx| crate::settings_overlay::SettingsHost::old_vault_left(ws, cx));
    assert_eq!(lines, vec![(Some(title), "gone.png \u{2014} No such file in the vault".to_string())]);
    drop(dir);
}

/// The committed made-up tone: 3 s of 440 Hz, Ogg Opus.
const TONE: &[u8] = include_bytes!("testdata/tone.opus");

fn audio_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    names
}

/// His opus recordings play in the app: an Audio block, an m4a with the
/// tone's length in the app's audio folder, and no temp file left.
#[test]
fn a_vault_opus_becomes_a_recording_that_plays() {
    let dir = crate::persistence::TestDir::new("vault-import-opus");
    let v = vault(&dir);
    std::fs::write(v.join("media/voice.opus"), TONE).unwrap();
    let mut lib = crate::persistence::open_library().unwrap();
    let n = lib.create_note("SYNC TEST opus", None).unwrap();
    let mut b = Block::new(BlockId(78), BlockKind::Text);
    b.text = RichText::plain("![[voice.opus]]");
    lib.get_mut(n).unwrap().blocks = vec![b];
    crate::persistence::save_changes(&mut lib);

    let r = run(&mut lib, &v).unwrap();
    assert_eq!((r.recordings, r.waiting, r.not_brought.len()), (1, 0, 0), "{r:?}");
    let again = crate::persistence::open_library().unwrap();
    let (src, len) = again.get(n).unwrap().blocks.iter().find_map(|b| if let BlockKind::Audio { src, duration_s } = &b.kind { Some((src.clone(), *duration_s)) } else { None }).expect("an Audio block, saved");
    assert!(src.ends_with(".m4a") && Path::new(&src).is_file(), "an m4a in the audio folder");
    assert!((len - 3.0).abs() < 0.2, "the tone's length: {len}");
    let audio = crate::persistence::app_dir().join("audio");
    assert_eq!(audio_files(&audio).len(), 1, "one file, no temp left: {:?}", audio_files(&audio));
    assert_eq!(std::fs::read(v.join("media/voice.opus")).unwrap(), TONE, "the vault's file as it was");

    // Run again: nothing more.
    let r = run(&mut lib, &v).unwrap();
    assert_eq!(r.recordings, 0);
    assert_eq!(audio_files(&audio).len(), 1);
    let _ = std::fs::remove_dir_all(&v);
}

/// Something named .opus that isn't audio, or too big, is listed as not
/// brought, and nothing is left in the audio folder.
#[test]
fn an_opus_that_isnt_audio_or_is_too_big_leaves_nothing() {
    let dir = crate::persistence::TestDir::new("vault-import-opus-bad");
    let audio = crate::persistence::app_dir().join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    let fake = dir.0.join("fake.opus");
    std::fs::write(&fake, b"not audio at all").unwrap();
    let half = dir.0.join("half.opus");
    std::fs::write(&half, &TONE[..40]).unwrap();
    let big = dir.0.join("big.opus");
    std::fs::File::create(&big).unwrap().set_len(OPUS_MAX + 1).unwrap();
    for (p, why) in [(&fake, "it couldn\u{2019}t be converted"), (&half, "it couldn\u{2019}t be converted"), (&big, "over 50 MB, too big to sync")] {
        assert_eq!(store_recording(p, &audio, RECORDING_MAX), Err(why.to_string()), "{p:?}");
        assert_eq!(audio_files(&audio), Vec::<String>::new(), "nothing left after {p:?}");
    }
}

/// The converter is macOS's own, by its full path; never ffmpeg.
#[test]
fn the_converter_is_macos_afconvert() {
    let (program, args) = opus_command(Path::new("/v/a.opus"), Path::new("/d/.x.part.m4a")).unwrap();
    assert_eq!(program, PathBuf::from("/usr/bin/afconvert"));
    assert_eq!(args, ["-f", "m4af", "-d", "aac", "/v/a.opus", "/d/.x.part.m4a"]);
}

/// What a conversion leaves is kept only when it ran and is a whole m4a:
/// a half-written file, or one left by a failed run, is removed.
#[test]
fn only_a_whole_m4a_is_kept() {
    let dir = crate::persistence::TestDir::new("vault-import-settle");
    let (part, to) = (dir.0.join(".x.part.m4a"), dir.0.join("x.m4a"));
    // A WAV plays, but isn't the m4a asked for.
    let mut wav = Vec::new();
    let data = vec![0u8; 16000];
    for part in [&b"RIFF"[..], &(36 + data.len() as u32).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &(data.len() as u32).to_le_bytes(), &data] {
        wav.extend_from_slice(part);
    }
    let bad = [b"not audio, as a cut-off run could leave".to_vec(), b"\0\0\0\x1cftypM4A but nothing after".to_vec(), wav];
    for bytes in bad {
        std::fs::write(&part, &bytes).unwrap();
        assert!(settle(Ok(()), &part, &to, RECORDING_MAX).is_err());
        assert!(!part.exists() && !to.exists(), "nothing kept from {:?}", &bytes[..12]);
    }
    std::fs::write(&part, b"anything").unwrap();
    assert_eq!(settle(Err("it couldn\u{2019}t be converted".into()), &part, &to, RECORDING_MAX), Err("it couldn\u{2019}t be converted".into()));
    assert!(!part.exists() && !to.exists(), "a failed run's file removed");

    // A real one is kept, with its length.
    let src = dir.0.join("t.opus");
    std::fs::write(&src, TONE).unwrap();
    let (program, args) = opus_command(&src, &part).unwrap();
    crate::pdf::run(&program, &args, std::time::Duration::from_secs(60)).unwrap();
    let len = settle(Ok(()), &part, &to, RECORDING_MAX).unwrap();
    assert!((len - 3.0).abs() < 0.2 && to.is_file() && !part.exists());
}

/// A recording that would be over the sync limit, as an m4a copied or as
/// one an opus became, is not kept: it waits, with the reason.
#[test]
fn a_recording_over_the_sync_limit_waits() {
    let dir = crate::persistence::TestDir::new("vault-import-limit");
    let audio = dir.0.join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    let opus = dir.0.join("t.opus");
    std::fs::write(&opus, TONE).unwrap();
    let (out, len) = store_recording(&opus, &audio, RECORDING_MAX).unwrap();
    assert!((len - 3.0).abs() < 0.2);
    let m4a = std::fs::metadata(&out).unwrap().len();
    // A limit the m4a is just over (the opus input has its own, 50 MB).
    let small = m4a - 1;
    std::fs::rename(&out, dir.0.join("t.m4a")).unwrap();
    let why = format!("over {} MB, too big to sync", small / (1024 * 1024));
    assert_eq!(store_recording(&opus, &audio, small), Err(why.clone()), "the opus's m4a");
    assert_eq!(audio_files(&audio), Vec::<String>::new(), "nothing kept");
    assert_eq!(store_recording(&dir.0.join("t.m4a"), &audio, small), Err(why), "an m4a, never copied whole");
    assert_eq!(audio_files(&audio), Vec::<String>::new(), "nothing kept");
    // At the limit it's kept.
    assert!(store_recording(&dir.0.join("t.m4a"), &audio, m4a).is_ok());
    assert_eq!(audio_files(&audio).len(), 1);
}

/// A vault m4a comes in by the same temp name and check: one that isn't
/// a recording is listed, not copied.
#[test]
fn a_vault_m4a_that_isnt_a_recording_is_not_copied() {
    let dir = crate::persistence::TestDir::new("vault-import-m4a-bad");
    let audio = dir.0.join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    let fake = dir.0.join("fake.m4a");
    std::fs::write(&fake, b"not a recording").unwrap();
    assert_eq!(store_recording(&fake, &audio, RECORDING_MAX), Err("it isn\u{2019}t a whole recording".into()));
    assert_eq!(audio_files(&audio), Vec::<String>::new());
}

/// A PDF a note names becomes a File block, saved: its file in
/// `assets/files/`, opened as the File block opens it, and a row to go to
/// the hub (file-sync.md step 8). A made-up vault only.
#[test]
fn a_vault_pdf_becomes_a_file_block_that_opens() {
    let dir = crate::persistence::TestDir::new("vault-import-pdf");
    let v = dir.0.with_extension("vault");
    let _ = std::fs::remove_dir_all(&v);
    std::fs::create_dir_all(v.join("papers")).unwrap();
    let pdf = b"%PDF-1.4 made-up paper".to_vec();
    std::fs::write(v.join("papers/Made-up paper.pdf"), &pdf).unwrap();
    std::fs::write(v.join("A.md"), "![[Made-up paper.pdf]]\n").unwrap();
    let mut lib = crate::persistence::open_library().unwrap();
    let n = lib.create_note("SYNC TEST vault pdf", None).unwrap();
    let mut b = Block::new(BlockId(78), BlockKind::Text);
    b.text = RichText::plain("![[Made-up paper.pdf]]");
    lib.get_mut(n).unwrap().blocks = vec![b];
    crate::persistence::save_changes(&mut lib);

    let r = run(&mut lib, &v).unwrap();
    assert_eq!((r.files, r.waiting, r.not_brought.len()), (1, 0, 0), "{r:?}");
    let again = crate::persistence::open_library().unwrap();
    let blocks = &again.get(n).unwrap().blocks;
    assert_eq!(blocks.len(), 1, "the block was only the reference: it became the File block");
    let BlockKind::File { path, name } = &blocks[0].kind else { panic!("{:?}", blocks[0].kind) };
    assert_eq!(name, "Made-up paper.pdf");
    let assets = crate::persistence::assets_dir();
    assert_eq!(std::fs::read(assets.join("files").join(path)).unwrap(), pdf);
    assert!(matches!(learning_skills_store::files::open(&assets, path), learning_skills_store::files::Open::Default(_)), "it opens in the Mac's default app");
    let conn = learning_skills_store::open_at(&crate::persistence::db_path()).unwrap();
    let row = learning_skills_store::assets::get(&conn, &format!("files/{path}")).unwrap().expect("a row");
    assert_eq!((row.have, row.pushed), (true, false), "to go to the hub");
    let _ = std::fs::remove_dir_all(&v);
}
