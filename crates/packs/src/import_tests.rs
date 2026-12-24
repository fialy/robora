//! A pack's pictures written whole or not at all: an import cut short
//! (a full disk) leaves the pictures folder as it was, and never touches
//! a file that was there before.

use crate::{Meta, Pack, build};
use learning_skills_core::{Block, BlockId, BlockKind, Library};
use std::cell::Cell;
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-packs-unit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png(red: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(4, 4, image::Rgb([red, 10, 10]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn meta() -> Meta {
    Meta {
        title: "Fractions".into(),
        description: "Practice.".into(),
        subject: "maths".into(),
        exam: None,
        language: "en".into(),
        tags: vec![],
        licence: "CC-BY-4.0".into(),
        author: "Sam".into(),
    }
}

/// A pack of one note with three pictures.
fn pack(name: &str) -> Pack {
    let assets = dir(name).join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let mut lib = Library::new();
    let root = lib.create_note("Fractions", None).unwrap();
    let mut blocks = Vec::new();
    for (i, red) in [10u8, 20, 30].into_iter().enumerate() {
        let file = format!("p{i}.png");
        std::fs::write(assets.join(&file), png(red)).unwrap();
        blocks.push(Block::new(BlockId(i as u64 + 1), BlockKind::Image { src: file, alt: None, width: None }));
    }
    lib.get_mut(root).unwrap().blocks = blocks;
    let p = build(&lib, root, &assets, meta()).unwrap().pack;
    assert_eq!(p.pictures.len(), 3);
    p
}

/// What's in a folder: each file's name and bytes.
fn contents(d: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(d)
        .map(|r| r.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap_or_default())).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// A disk that fills on the `n`-th picture (from 1): half its bytes
/// written, then "No space left on device".
fn full_on(n: usize) -> impl Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()> {
    let seen = Cell::new(0);
    move |f, bytes| {
        seen.set(seen.get() + 1);
        if seen.get() == n {
            std::io::Write::write_all(f, &bytes[..bytes.len() / 2])?;
            return Err(std::io::Error::from_raw_os_error(28));
        }
        std::io::Write::write_all(f, bytes)
    }
}

#[test]
fn an_import_cut_short_by_a_full_disk_leaves_the_pictures_folder_as_it_was() {
    let p = pack("cut-a");
    let assets = dir("cut-d").join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("mine.png"), png(99)).unwrap();
    let before = contents(&assets);
    let mut lib = Library::new();
    let notes = lib.len();
    let got = super::import_in(&mut lib, &p, None, &assets, 0, None, &full_on(2));
    assert!(matches!(got, Err(crate::PackError::Io(_))), "{got:?}");
    assert_eq!(contents(&assets), before, "the pictures folder as it was");
    assert_eq!(lib.len(), notes, "no note made");
}

#[test]
fn after_an_import_cut_short_the_next_try_succeeds() {
    let p = pack("again-a");
    let assets = dir("again-d").join("assets");
    let mut lib = Library::new();
    // Twice cut short: before, that took the pack name and then the hash
    // name, and every later try failed.
    for _ in 0..2 {
        assert!(super::import_in(&mut lib, &p, None, &assets, 0, None, &full_on(1)).is_err());
    }
    let got = super::import(&mut lib, &p, None, &assets, 0, None).unwrap();
    assert_eq!(got.pictures, p.manifest.pictures.iter().map(|m| m.file.clone()).collect::<Vec<_>>(), "under their own names");
    for (name, bytes) in got.pictures.iter().zip(&p.pictures) {
        assert_eq!(&std::fs::read(assets.join(name)).unwrap(), bytes);
    }
    assert_eq!(contents(&assets).len(), 3, "nothing else left behind");
}

#[test]
fn a_file_already_there_with_a_pictures_name_is_never_touched() {
    let p = pack("there-a");
    let assets = dir("there-d").join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    // The downloader's own file under the first picture's pack name, and
    // the same picture already stored under the second's.
    let mine = png(77);
    std::fs::write(assets.join(&p.manifest.pictures[0].file), &mine).unwrap();
    std::fs::write(assets.join(&p.manifest.pictures[1].file), &p.pictures[1]).unwrap();
    let before = contents(&assets);
    let mut lib = Library::new();
    assert!(super::import_in(&mut lib, &p, None, &assets, 0, None, &full_on(2)).is_err());
    assert_eq!(contents(&assets), before, "theirs untouched, ours gone");
    let got = super::import(&mut lib, &p, None, &assets, 0, None).unwrap();
    assert_eq!(std::fs::read(assets.join(&p.manifest.pictures[0].file)).unwrap(), mine, "theirs untouched after a good import too");
    assert_ne!(got.pictures[0], p.manifest.pictures[0].file);
}
