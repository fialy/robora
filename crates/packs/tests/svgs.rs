//! SVGs in packs (docs/tasks/svg-packs.md): this crate never draws one.
//! It reads each as XML for what it may hold (`svg::check_shared`); then
//! whoever reads the pack says how its SVGs are checked (the Mac's and the
//! server's helper, the phone's own check). One bad SVG refuses the whole
//! pack. At most `MAX_SVGS` in a pack.

use learning_skills_core::{Block, BlockId, BlockKind, Library};
use learning_skills_packs::{MAX_SVGS, Meta, Pack, PackError, SvgCheck, SvgProblem, build, import};
use std::path::PathBuf;
use std::sync::Mutex;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-packs-svg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn meta() -> Meta {
    Meta { title: "Shapes".into(), description: "Some drawings.".into(), subject: "maths".into(), exam: None, language: "en".into(), tags: vec![], licence: "CC-BY-4.0".into(), author: "Sam".into() }
}

fn drawing(i: usize) -> Vec<u8> {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="{}" height="10"/></svg>"#, i + 1).into_bytes()
}

fn image(k: BlockKind) -> Block {
    Block::new(BlockId(learning_skills_core::block::random_block_id()), k)
}

/// Three clip paths in a circle: crashes usvg on any stack.
fn circle() -> Vec<u8> {
    let mut b = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs>"#);
    for i in 0..3 {
        b += &format!(r#"<clipPath id="a{i}"><rect width="10" height="10" clip-path="url(#a{})"/></clipPath>"#, (i + 1) % 3);
    }
    b += r#"</defs><rect width="50" height="50" clip-path="url(#a0)"/></svg>"#;
    b.into_bytes()
}

/// A pack of one note showing `svgs`, built from a library of its own.
fn pack_of(name: &str, svgs: &[Vec<u8>]) -> Pack {
    let d = dir(name);
    let assets = d.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let mut lib = Library::new();
    let root = lib.create_note("Shapes", None).unwrap();
    let mut blocks = vec![];
    for (i, svg) in svgs.iter().enumerate() {
        std::fs::write(assets.join(format!("d{i}.svg")), svg).unwrap();
        blocks.push(image(BlockKind::Image { src: format!("d{i}.svg"), alt: None, width: None }));
    }
    lib.get_mut(root).unwrap().blocks = blocks;
    build(&lib, root, &assets, meta()).unwrap().pack
}

/// The reader's check: what it was asked, and its answer for the circle.
struct Asked {
    seen: Mutex<Vec<Vec<u8>>>,
    circle: Result<(), SvgProblem>,
}

impl Asked {
    fn new(circle: Result<(), SvgProblem>) -> Asked {
        Asked { seen: Mutex::default(), circle }
    }
}

impl SvgCheck for Asked {
    fn check_svg(&self, bytes: &[u8]) -> Result<(), SvgProblem> {
        self.seen.lock().unwrap().push(bytes.to_vec());
        if bytes == circle() { self.circle.clone() } else { Ok(()) }
    }
}

/// The crafted file reaches only the reader's check, never this crate's
/// own parsing: built, zipped and read with it in, nothing here crashes.
/// The reader's "bad" refuses the whole pack and names the file.
#[test]
fn a_packs_svgs_go_to_the_readers_check_and_one_bad_one_refuses_it() {
    let pack = pack_of("bad", &[drawing(0), circle()]);
    let zip = pack.to_zip().unwrap();
    let asked = Asked::new(Err(SvgProblem::Bad("it crashed the helper".into())));
    match Pack::from_zip(&zip, &asked) {
        Err(e @ PackError::BadSvg { .. }) => {
            let at = pack.pictures.iter().position(|b| *b == circle()).unwrap();
            assert!(e.to_string().contains(pack.manifest.pictures[at].file.as_str()), "names the file: {e}");
        }
        other => panic!("{other:?}"),
    }
    assert!(asked.seen.lock().unwrap().contains(&circle()), "asked about the circle");
    // A reader whose check takes it: read whole.
    assert!(Pack::from_zip(&zip, &Asked::new(Ok(()))).is_ok());
}

/// A check that can't answer now is "try again", not a bad pack.
#[test]
fn a_check_that_cant_answer_is_try_again() {
    let zip = pack_of("later", &[circle()]).to_zip().unwrap();
    let asked = Asked::new(Err(SvgProblem::Unavailable("the SVG helper is busy".into())));
    assert!(matches!(Pack::from_zip(&zip, &asked), Err(PackError::TryLater(_))));
}

/// At most `MAX_SVGS` drawings in a pack: one more is refused, before any
/// is checked, when building and when reading.
#[test]
fn a_pack_with_more_than_200_svgs_is_refused() {
    assert_eq!(MAX_SVGS, 200);
    let many: Vec<Vec<u8>> = (0..=MAX_SVGS).map(drawing).collect();
    let d = dir("many");
    let assets = d.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let mut lib = Library::new();
    let root = lib.create_note("Shapes", None).unwrap();
    lib.get_mut(root).unwrap().blocks = many
        .iter()
        .enumerate()
        .map(|(i, svg)| {
            std::fs::write(assets.join(format!("d{i}.svg")), svg).unwrap();
            image(BlockKind::Image { src: format!("d{i}.svg"), alt: None, width: None })
        })
        .collect();
    assert!(matches!(build(&lib, root, &assets, meta()), Err(PackError::TooManySvgs(n)) if n == MAX_SVGS + 1));
    // Exactly the limit is fine.
    let ok = pack_of("two-hundred", &many[..MAX_SVGS]);
    let asked = Asked::new(Ok(()));
    assert!(Pack::from_zip(&ok.to_zip().unwrap(), &asked).is_ok());
    assert_eq!(asked.seen.lock().unwrap().len(), MAX_SVGS);
}

/// An ordinary pack with SVGs: read, imported, its drawings written as
/// they were.
#[test]
fn an_ordinary_pack_with_svgs_reads_and_imports_as_before() {
    let pack = pack_of("ordinary", &[drawing(0), drawing(1)]);
    let read = Pack::from_zip(&pack.to_zip().unwrap(), &Asked::new(Ok(()))).unwrap();
    assert_eq!(read, pack);
    let d = dir("ordinary-d");
    let mut lib = Library::new();
    let got = import(&mut lib, &read, None, &d.join("assets"), 0, None).unwrap();
    assert_eq!(got.pictures.len(), 2);
    for name in &got.pictures {
        let bytes = std::fs::read(d.join("assets").join(name)).unwrap();
        assert!(bytes == drawing(0) || bytes == drawing(1));
    }
}

/// A drawing from someone else holds only what draws
/// (`svg::check_shared`): one with a script refuses the pack when it's
/// read (published to the server, imported on a device), whatever the
/// reader's own check says, and names the file. The reader is never asked
/// about it. Packs that only draw read as before.
#[test]
fn a_drawing_with_a_script_refuses_the_pack_whatever_the_readers_check_says() {
    let scripted = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><script>alert(1)</script><rect width="5" height="5"/></svg>"#.to_vec();
    let outside = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><use href="https://example.org/x.svg#a"/></svg>"##.to_vec();
    for (name, bad) in [("scripted", scripted), ("outside", outside)] {
        let pack = pack_of(name, &[drawing(0), bad.clone()]);
        let asked = Asked::new(Ok(()));
        match Pack::from_zip(&pack.to_zip().unwrap(), &asked) {
            Err(e @ PackError::BadSvg { .. }) => {
                let at = pack.pictures.iter().position(|b| *b == bad).unwrap();
                assert!(e.to_string().contains(pack.manifest.pictures[at].file.as_str()), "names the file: {e}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert!(!asked.seen.lock().unwrap().contains(&bad), "{name}: the reader was asked about it");
    }
    assert!(Pack::from_zip(&pack_of("drawn", &[drawing(0), circle()]).to_zip().unwrap(), &Asked::new(Ok(()))).is_ok());
}
