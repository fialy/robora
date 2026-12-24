//! A picture's `src` from a note (synced, pasted Markdown) is read only as
//! a plain name inside `assets/` (boundary-audit gap 4): an absolute path,
//! `..`, a folder or a link leading out of `assets/` is never opened. A
//! recording's only inside this Mac's `audio/`.

use super::image;
use crate::editor::Editor;
use gpui::{AppContext, IntoElement, TestAppContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document};
use std::path::{Path, PathBuf};

fn png(p: &Path) {
    ::image::RgbaImage::from_pixel(6, 4, ::image::Rgba([200, 30, 30, 255])).save(p).unwrap();
}

/// A picture outside the library, and the ways a note could name it.
fn outside(dir: &crate::persistence::TestDir) -> (PathBuf, Vec<String>) {
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(assets.join("sub")).unwrap();
    let out = dir.0.join("his-own.png");
    png(&out);
    png(&assets.join("sub").join("x.png"));
    std::os::unix::fs::symlink(&out, assets.join("link.png")).unwrap();
    let srcs = vec![out.to_string_lossy().into_owned(), "../his-own.png".into(), "sub/x.png".into(), "link.png".into(), "/dev/zero".into()];
    (out, srcs)
}

#[test]
fn only_a_plain_name_in_assets_resolves() {
    let dir = crate::persistence::TestDir::new("picture-paths");
    let assets = crate::persistence::assets_dir();
    let (_, srcs) = outside(&dir);
    for src in &srcs {
        let p = image::resolve(src);
        assert!(p.starts_with(&assets) && !p.exists(), "{src} resolves to {p:?}");
        assert_eq!(image::file_of(src), None, "{src}: no file of ours");
    }
    png(&assets.join("sync-test.png"));
    assert_eq!(image::resolve("sync-test.png"), assets.join("sync-test.png"));
    // A file from the Finder is stored first, so it still goes in.
    let src = image::store_file(&dir.0.join("his-own.png")).expect("stored");
    assert!(image::resolve(&src).is_file() && image::resolve(&src).starts_with(&assets));
}

#[gpui::test]
fn drawing_a_note_never_opens_a_file_outside_assets(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let dir = crate::persistence::TestDir::new("picture-paths-draw");
    let (out, srcs) = outside(&dir);
    let assets = crate::persistence::assets_dir();
    png(&assets.join("sync-test.png"));
    let pic = |i: u64, src: &str| Block::new(BlockId(i), BlockKind::Image { src: src.into(), alt: None, width: None });
    let mut blocks = vec![pic(1, "sync-test.png")];
    blocks.extend(srcs.iter().enumerate().map(|(i, s)| pic(2 + i as u64, s)));
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, Document { blocks, ..Document::default() })));
    for _ in 0..3 {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(800.), px(2000.)), move |_, _| e.clone().into_any_element());
        cx.run_until_parked();
    }
    assert!(image::known(&assets.join("sync-test.png")).is_some(), "the plain name is read");
    for p in [out.clone(), assets.join("sub").join("x.png"), assets.join("link.png"), PathBuf::from("/dev/zero")] {
        assert_eq!(image::known(&p), None, "{p:?} was read");
    }
    assert!(image::held_paths().iter().all(|p| p.starts_with(&assets)), "{:?}", image::held_paths());
}

#[test]
fn a_recording_is_only_one_in_this_mac_s_audio_folder() {
    let dir = crate::persistence::TestDir::new("clip-paths");
    let audio = crate::persistence::app_dir().join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    let ours = audio.join("sync-test.m4a");
    std::fs::write(&ours, b"m4a").unwrap();
    let theirs = dir.0.join("his-own.m4a");
    std::fs::write(&theirs, b"m4a").unwrap();
    std::os::unix::fs::symlink(&theirs, audio.join("link.m4a")).unwrap();
    let src = ours.to_string_lossy().into_owned();
    assert_eq!(crate::recording::clip_file(&src), Some(ours.canonicalize().unwrap()), "the resolved path");
    // A bare name is its file in audio/ (the owner, 2026-12-22); an old
    // path, another Mac's too, is read by its file name.
    assert_eq!(crate::recording::clip_file("sync-test.m4a"), Some(ours.canonicalize().unwrap()), "a bare name");
    assert_eq!(crate::recording::clip_file("/Users/another/audio/sync-test.m4a"), Some(ours.canonicalize().unwrap()), "another Mac's path");
    for src in [theirs.to_string_lossy().into_owned(), audio.join("link.m4a").to_string_lossy().into_owned(), "his-own.m4a".into(), audio.join("../his-own.m4a").to_string_lossy().into_owned(), "/dev/zero".into()] {
        assert_eq!(crate::recording::clip_file(&src), None, "{src}");
    }
}

#[gpui::test]
fn a_recording_pointing_outside_audio_never_plays(cx: &mut TestAppContext) {
    use crate::clip::tests::{ONE, sel, setup, sounding};
    let (_g, ws, _n, cx) = setup("clip-outside", cx);
    let theirs = crate::persistence::app_dir().join("his-own.m4a");
    let BlockKind::Audio { src, .. } = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == ONE).unwrap().kind.clone()) else { panic!() };
    std::fs::copy(&src, &theirs).unwrap();
    crate::recording::tests::edit(&ws, cx, |c| {
        let b = c.doc.blocks.iter_mut().find(|b| b.id == ONE).unwrap();
        b.kind = BlockKind::Audio { src: theirs.to_string_lossy().into_owned(), duration_s: 3. };
    });
    cx.run_until_parked();
    let play = cx.debug_bounds(sel("audio-play", ONE)).expect("its play button");
    cx.simulate_click(play.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(sounding(), [], "a file outside audio/ isn't played");
}

/// What plays is the file the check resolved, not the `src` as written:
/// the check and the open name the same file.
#[gpui::test]
fn a_recording_plays_the_file_its_check_resolved(cx: &mut TestAppContext) {
    use crate::clip::tests::{ONE, PLAYED, sel, setup, sounding};
    let (_g, ws, _n, cx) = setup("clip-resolved", cx);
    let BlockKind::Audio { src, .. } = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == ONE).unwrap().kind.clone()) else { panic!() };
    let file = std::path::Path::new(&src);
    let roundabout = file.parent().unwrap().join("..").join("audio").join(file.file_name().unwrap());
    crate::recording::tests::edit(&ws, cx, |c| {
        let b = c.doc.blocks.iter_mut().find(|b| b.id == ONE).unwrap();
        b.kind = BlockKind::Audio { src: roundabout.to_string_lossy().into_owned(), duration_s: 3. };
    });
    cx.run_until_parked();
    PLAYED.with_borrow_mut(Vec::clear);
    let play = cx.debug_bounds(sel("audio-play", ONE)).expect("its play button");
    cx.simulate_click(play.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(sounding().len(), 1, "it plays");
    assert_eq!(PLAYED.with_borrow(|p| p.clone()), vec![file.canonicalize().unwrap()], "the resolved file");
}

/// A reply's own drawn SVG resolves (it's drawn from this app's folder for
/// them); an SVG anywhere else, or a link in that folder leading out, or
/// a picture there that isn't an SVG, doesn't.
#[test]
fn only_this_app_s_reply_drawings_resolve_outside_assets() {
    let dir = crate::persistence::TestDir::new("picture-paths-reply-svg");
    let assets = crate::persistence::assets_dir();
    let drawn = crate::reply_pictures::reply_svgs_dir();
    std::fs::create_dir_all(&drawn).unwrap();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#;
    let ours = drawn.join("abc.svg");
    std::fs::write(&ours, svg).unwrap();
    let src = ours.to_string_lossy().into_owned();
    assert_eq!(image::resolve(&src), ours.canonicalize().unwrap(), "a reply's drawing, resolved");
    let elsewhere = dir.0.join("his.svg");
    std::fs::write(&elsewhere, svg).unwrap();
    std::os::unix::fs::symlink(&elsewhere, drawn.join("link.svg")).unwrap();
    png(&drawn.join("x.png"));
    // Another app's folder (another process id): not this app's drawings.
    let other = drawn.with_file_name(format!("robora-reply-svgs-{}", std::process::id() + 1));
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("abc.svg"), svg).unwrap();
    for p in [elsewhere.clone(), drawn.join("link.svg"), drawn.join("x.png"), drawn.join("gone.svg"), other.join("abc.svg")] {
        let r = image::resolve(&p.to_string_lossy());
        assert!(r.starts_with(&assets) && !r.exists(), "{p:?} resolves to {r:?}");
    }
}
