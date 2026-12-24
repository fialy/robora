//! Packs end to end: build from one library, through a zip, imported as a
//! copy into another (the downloader's). Every library and folder here is
//! temporary.

use learning_skills_core::format::markdown::from_markdown;
use learning_skills_core::links::{NoteLink, doc_links};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, Marks, RichText, Table, TableCell};
use learning_skills_packs::{FindingKind, Meta, Origin, Pack, PackError, SvgCheck, SvgProblem, build, import, scan};

/// A reader that takes every SVG (these tests' drawings are their own).
struct TakeAll;

impl SvgCheck for TakeAll {
    fn check_svg(&self, _: &[u8]) -> Result<(), SvgProblem> {
        Ok(())
    }
}
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsk-packs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 20 December 2026, 15:30 UTC: the day a copy was downloaded.
const DAY: i64 = 1_797_724_800 + 15 * 3600 + 1800;

#[test]
fn the_download_date_reads_as_people_say_it() {
    use learning_skills_packs::long_date;
    assert_eq!(long_date(DAY), "20 December 2026");
    assert_eq!(long_date(1_797_000_000), "11 December 2026");
    assert_eq!(long_date(951_782_400), "29 February 2000");
    assert_eq!(long_date(0), "1 January 1970");
}

fn meta() -> Meta {
    Meta {
        title: "Fractions".into(),
        description: "Practice with fractions.".into(),
        subject: "maths".into(),
        exam: Some("GCSE Maths".into()),
        language: "en".into(),
        tags: vec!["fractions".into()],
        licence: "CC-BY-4.0".into(),
        author: "Sam".into(),
    }
}

fn png(w: u32, h: u32, red: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([red, 10, 10]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn text(s: &str) -> Block {
    let mut b = Block::new(BlockId(learning_skills_core::block::random_block_id()), BlockKind::Text);
    b.text = RichText::plain(s);
    b
}

/// A paragraph: `before`, a note link to `slug` showing `shown`, `after`.
fn link(before: &str, slug: &str, shown: &str, after: &str) -> Block {
    let mut b = text("");
    b.text = RichText::default();
    b.text.push(before, Marks::default());
    b.text.push(shown, Marks { link: Some(NoteLink::note(slug).url()), ..Default::default() });
    b.text.push(after, Marks::default());
    b
}

fn kind(k: BlockKind) -> Block {
    Block::new(BlockId(learning_skills_core::block::random_block_id()), k)
}

/// The author's library: "Outside", and "Fractions" (the pack's root)
/// with "Halves" (and "Quarters" under it) and "Thirds" under it.
struct Author {
    lib: Library,
    assets: PathBuf,
    root: DocId,
    halves: DocId,
    quarters: DocId,
    outside: DocId,
    pic: Vec<u8>,
}

fn author(name: &str) -> Author {
    let d = dir(name);
    let assets = d.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let pic = png(8, 6, 200);
    std::fs::write(assets.join("Screenshot 2001-02-03.png"), &pic).unwrap();
    let mut lib = Library::new();
    let outside = lib.create_note("Outside", None).unwrap();
    let root = lib.create_note("Fractions", None).unwrap();
    let halves = lib.create_note("Halves", Some(root)).unwrap();
    let quarters = lib.create_note("Quarters", Some(halves)).unwrap();
    let thirds = lib.create_note("Thirds", Some(root)).unwrap();
    let (s_out, s_halves, s_quarters) = (lib.slug(outside).unwrap().to_string(), lib.slug(halves).unwrap().to_string(), lib.slug(quarters).unwrap().to_string());

    let mut cells = Table::default();
    let mut cell = RichText::default();
    cell.push("see ", Marks::default());
    cell.push("Halves", Marks { link: Some(NoteLink::note(&s_halves).url()), ..Default::default() });
    cells.rows = vec![
        vec![TableCell { text: RichText::plain("Fraction"), id: BlockId(11) }, TableCell { text: RichText::plain("Note"), id: BlockId(12) }],
        vec![TableCell { text: RichText::plain("1/2"), id: BlockId(13) }, TableCell { text: cell, id: BlockId(14) }],
    ];
    cells.col_aligns = vec![Default::default(); 2];
    let mut code = kind(BlockKind::Code { lang: None });
    code.text = RichText::plain("let x = [[not a link]];");
    lib.get_mut(root).unwrap().blocks = vec![
        text("A fraction is a part of a whole."),
        link("Start with ", &s_halves, "Halves", "."),
        link("Then ", &s_quarters, &s_quarters, ", shown by its slug."),
        link("Compare with ", &s_out, "Outside", ", which isn't in the pack."),
        text("Also see [[Outside]] and [[Thirds|the thirds]]."),
        kind(BlockKind::Table(cells)),
        code,
        kind(BlockKind::Image { src: "Screenshot 2001-02-03.png".into(), alt: Some("a red box".into()), width: None }),
        kind(BlockKind::Image { src: "https://example.org/pie.png".into(), alt: None, width: None }),
        kind(BlockKind::Image { src: "/Users/sam/Desktop/secret.png".into(), alt: None, width: None }),
        kind(BlockKind::Audio { src: "rec.m4a".into(), duration_s: 3.0 }),
        kind(BlockKind::File { path: "/Users/sam/Documents/answers.pdf".into(), name: "answers.pdf".into() }),
    ];
    lib.get_mut(halves).unwrap().blocks = from_markdown("One of two equal parts.\n\n- 1/2 of 4 is 2\n- 1/2 of 6 is 3");
    lib.get_mut(quarters).unwrap().blocks = vec![link("Back to ", &s_halves, "Halves", ".")];
    lib.get_mut(thirds).unwrap().blocks = from_markdown("One of three.");
    Author { lib, assets, root, halves, quarters, outside, pic }
}

/// The downloader's library: a note of their own titled "Outside" (the
/// same title as the author's note outside the pack) and "Thirds".
fn downloader(name: &str) -> (Library, PathBuf, DocId, DocId) {
    let d = dir(name);
    let mut lib = Library::new();
    let mine = lib.create_note("Maths", None).unwrap();
    let outside = lib.create_note("Outside", Some(mine)).unwrap();
    lib.create_note("Thirds", Some(mine)).unwrap();
    (lib, d.join("assets"), mine, outside)
}

fn texts(lib: &Library, id: DocId) -> Vec<String> {
    lib.get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect()
}

/// Every note link in a note (marks and `[[…]]` text), as its target.
fn links(lib: &Library, id: DocId) -> Vec<String> {
    doc_links(&lib.get(id).unwrap().blocks, "self").into_iter().map(|(s, _)| s).collect()
}

fn all_ids(blocks: &[Block]) -> Vec<u64> {
    let mut out = Vec::new();
    for b in blocks {
        out.push(b.id.0);
        if let BlockKind::Table(t) = &b.kind {
            out.extend(t.rows.iter().flatten().map(|c| c.id.0));
        }
        out.extend(all_ids(&b.children));
    }
    out
}

/// Export as a pack, then import: the same titles, tree and text; new
/// slugs and block ids; links to the copies; links out as plain text.
#[test]
fn a_pack_round_trips_into_a_copy() {
    let a = author("round");
    let built = build(&a.lib, a.root, &a.assets, meta()).unwrap();
    let zip = built.pack.to_zip().unwrap();
    let pack = Pack::from_zip(&zip, &TakeAll).unwrap();
    assert_eq!(pack, built.pack);

    let (mut lib, assets, under, _) = downloader("round-d");
    let before = lib.len();
    let origin = Origin { id: "pk_7d2f9a".into(), version: 3 };
    let got = import(&mut lib, &pack, Some(under), &assets, DAY, Some(&origin)).unwrap();
    assert_eq!(lib.len(), before + 4);

    // The tree: the same titles, in the same shape, under `under`.
    let title = |id: DocId| lib.get(id).unwrap().title.text.clone();
    assert_eq!(lib.parent(got.root), Some(under));
    let kids: Vec<String> = lib.children(got.root).iter().map(|&c| title(c)).collect();
    assert_eq!(kids, ["Halves", "Thirds"]);
    let halves = lib.children(got.root)[0];
    let quarters = lib.children(halves)[0];
    assert_eq!(title(quarters), "Quarters");

    // New slugs (UUIDs from create_note), none of the author's.
    let author_slugs: Vec<String> = [a.root, a.halves, a.quarters, a.outside].iter().map(|&i| a.lib.slug(i).unwrap().to_string()).collect();
    for &n in &got.notes {
        let s = lib.slug(n).unwrap();
        assert_eq!(s.len(), 36, "{s}");
        assert!(!author_slugs.iter().any(|x| x == s));
        assert!(lib.get(n).unwrap().created_at > 0);
    }

    // The text.
    let root = texts(&lib, got.root);
    assert_eq!(root[0], "A fraction is a part of a whole.");
    assert_eq!(root[1], "Start with Halves.");
    assert_eq!(root[2], "Then Quarters, shown by its slug.", "a link showing its slug shows the title instead");
    assert_eq!(root[3], "Compare with Outside, which isn't in the pack.");
    assert_eq!(root[4], "Also see Outside and the thirds.");
    assert!(root.last().unwrap().starts_with("From \u{201C}Fractions\u{201D} by Sam, version 3. Licence: CC BY 4.0. Downloaded 20 December 2026."));
    assert_eq!(texts(&lib, quarters), ["Back to Halves."]);
    let h = lib.get(halves).unwrap();
    assert_eq!(h.blocks.len(), 3, "{:?}", texts(&lib, halves));

    // Links point at the copies, and nowhere else.
    let copy_slug = |id: DocId| lib.slug(id).unwrap().to_string();
    let rl = links(&lib, got.root);
    assert!(rl.contains(&copy_slug(halves)) && rl.contains(&copy_slug(quarters)) && rl.contains(&lib.slug(lib.children(got.root)[1]).unwrap().to_string()), "{rl:?}");
    let copies: Vec<String> = got.notes.iter().map(|&n| copy_slug(n)).collect();
    for &n in &got.notes {
        for l in links(&lib, n) {
            assert!(copies.contains(&l), "a link out of the copies: {l}");
        }
    }
    // The table's link, too.
    let table = lib.get(got.root).unwrap().blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) => Some(t.clone()),
        _ => None,
    });
    let cell = &table.expect("the table came through").rows[1][1].text;
    assert_eq!(cell.text, "see Halves");
    assert!(cell.spans().any(|(_, m)| m.link.as_deref() == Some(NoteLink::note(copy_slug(halves)).url().as_str())));
    // Code is kept as it was.
    assert!(root.iter().any(|t| t == "let x = [[not a link]];"));

    // Pictures: the local one copied by hash, the web one kept, the path
    // on the author's Mac left out.
    assert_eq!(got.pictures.len(), 1);
    assert_eq!(std::fs::read(assets.join(&got.pictures[0])).unwrap(), a.pic);
    let srcs: Vec<String> = lib.get(got.root).unwrap().blocks.iter().filter_map(|b| match &b.kind {
        BlockKind::Image { src, .. } => Some(src.clone()),
        _ => None,
    }).collect();
    assert_eq!(srcs, [got.pictures[0].clone(), "https://example.org/pie.png".to_string()]);
    assert!(!lib.get(got.root).unwrap().blocks.iter().any(|b| matches!(b.kind, BlockKind::Audio { .. } | BlockKind::File { .. })));

    // New random ids, all different, none of the author's.
    let author_ids: Vec<u64> = [a.root, a.halves, a.quarters].iter().flat_map(|&i| all_ids(&a.lib.get(i).unwrap().blocks)).collect();
    let mut ids: Vec<u64> = got.notes.iter().flat_map(|&n| all_ids(&lib.get(n).unwrap().blocks)).collect();
    assert!(ids.iter().all(|i| *i > 1_000_000 && *i < 1 << 63 && !author_ids.contains(i)));
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "block ids are unique");

    // What the preview reports as left out.
    let lost = &built.left_out[0];
    assert_eq!((lost.recordings, lost.files, lost.missing_pictures), (1, 1, 1));
    assert_eq!(lost.links_out, ["Outside", "Outside"]);
    assert_eq!(lost.web_pictures, ["https://example.org/pie.png"]);
}

/// Nothing private of the author's goes into the zip: no slug, no block
/// id, no path, no picture's own name.
#[test]
fn the_zip_holds_no_slug_id_or_path_of_the_author() {
    let a = author("private");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let mut all = serde_json::to_string(&pack.manifest).unwrap();
    for n in &pack.notes {
        all.push_str(n);
    }
    let slugs: Vec<String> = (1..=5).map(|i| a.lib.slug(DocId(i)).unwrap().to_string()).collect();
    for s in &slugs {
        assert!(!all.contains(s.as_str()), "slug {s} in the pack");
    }
    for id in [a.root, a.halves, a.quarters].iter().flat_map(|&i| all_ids(&a.lib.get(i).unwrap().blocks)) {
        if id > 1000 {
            assert!(!all.contains(&id.to_string()), "block id {id} in the pack");
        }
    }
    for p in ["/Users/", "Screenshot", "secret.png", "answers.pdf", "rec.m4a"] {
        assert!(!all.contains(p), "{p} in the pack");
    }
    assert!(pack.notes[0].contains("[[p2|Halves]]") || pack.notes[0].contains("[[p2]]"), "{}", pack.notes[0]);
}

/// A pack's text may name the downloader's own notes, by slug or title:
/// after import, no link resolves to any of them.
#[test]
fn an_imported_link_never_reaches_the_downloaders_own_notes() {
    let a = author("theirs");
    let mut pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let (mut lib, assets, mine, outside) = downloader("theirs-d");
    let my_slug = lib.slug(outside).unwrap().to_string();
    let my_root = lib.slug(mine).unwrap().to_string();
    pack.notes[1] = format!(
        "By slug: [[{my_slug}]] and [[{my_root}|my maths]].\n\nBy title: [[Outside]], [[Maths#Intro]] and \\[\\[Thirds\\]\\].\n\nIn a table:\n\n| a | b |\n|---|---|\n| [[{my_slug}]] | [[Outside]] |\n\n[x]({}) and [y](file:///etc/passwd)\n",
        format_args!("note:{my_slug}")
    );
    pack.seal();
    let got = import(&mut lib, &pack, None, &assets, DAY, None).unwrap();
    let mine_all: Vec<String> = [mine, outside].iter().map(|&i| lib.slug(i).unwrap().to_string()).chain(["Outside".into(), "Maths".into(), "Thirds".into()]).collect();
    for &n in &got.notes {
        for l in links(&lib, n) {
            assert!(!mine_all.contains(&l), "{l} reaches the downloader's own notes");
            assert!(got.notes.iter().any(|&c| lib.slug(c) == Some(l.as_str())), "{l} isn't a copy");
        }
        for b in &lib.get(n).unwrap().blocks {
            for (_, m) in b.text.spans() {
                if let Some(u) = &m.link {
                    assert!(!u.starts_with("file:"), "{u}");
                }
            }
        }
    }
    let halves = texts(&lib, got.notes[1]);
    assert!(halves[0].starts_with("By slug: ") && halves[0].contains("my maths"), "{halves:?}");
}

/// Writes `pack` as a zip without checking it (as someone else might).
fn zip_of(pack: &Pack) -> Vec<u8> {
    pack.to_zip().unwrap()
}

fn untouched(lib: &Library, n: usize, assets: &Path) {
    assert_eq!(lib.len(), n, "a note was made");
    assert!(!assets.exists() || std::fs::read_dir(assets).unwrap().next().is_none(), "a picture was written");
}

/// A tree that isn't one is refused, before anything is written: a
/// cycle, a parent that's missing, a second root, keys out of order.
#[test]
fn a_pack_whose_tree_isnt_a_tree_is_refused() {
    let a = author("tree");
    let good = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let cases: Vec<(&str, Box<dyn Fn(&mut Pack)>)> = vec![
        ("cycle", Box::new(|p: &mut Pack| {
            p.manifest.notes[1].parent = Some("p3".into());
            p.manifest.notes[2].parent = Some("p2".into());
        })),
        ("missing parent", Box::new(|p: &mut Pack| p.manifest.notes[2].parent = Some("p9".into()))),
        ("a second root", Box::new(|p: &mut Pack| p.manifest.notes[3].parent = None)),
        ("the root has a parent", Box::new(|p: &mut Pack| p.manifest.notes[0].parent = Some("p2".into()))),
        ("itself as parent", Box::new(|p: &mut Pack| p.manifest.notes[2].parent = Some("p3".into()))),
        ("keys out of order", Box::new(|p: &mut Pack| p.manifest.notes.swap(1, 2))),
        ("a file that isn't the note's", Box::new(|p: &mut Pack| p.manifest.notes[1].file = "../../x.md".into())),
    ];
    for (what, change) in cases {
        let mut p = good.clone();
        change(&mut p);
        p.seal();
        assert!(matches!(Pack::from_zip(&zip_of(&p), &TakeAll), Err(PackError::Invalid(_))), "{what}: the zip was taken");
        let (mut lib, assets, _, _) = downloader(&format!("tree-{}", what.replace(' ', "-")));
        let n = lib.len();
        assert!(import(&mut lib, &p, None, &assets, DAY, None).is_err(), "{what}: imported");
        untouched(&lib, n, &assets);
    }
}

/// A pack changed, cut short or padded is refused, and nothing is written.
#[test]
fn a_tampered_pack_is_refused_before_anything_is_written() {
    let a = author("tamper");
    let good = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;

    // A note changed after sealing: the hash.
    let mut p = good.clone();
    p.notes[1].push_str("\n\nAdded later.");
    assert!(matches!(Pack::from_zip(&zip_of(&p), &TakeAll), Err(PackError::Invalid(e)) if e.contains("hash")));

    // A picture that isn't one, even with its hash right.
    let mut p = good.clone();
    let junk = b"not a png at all, just text".to_vec();
    let sha = learning_skills_store::assets::sha256_hex(&junk);
    p.manifest.pictures[0] = learning_skills_packs::PictureEntry { file: format!("{}.png", &sha[..32]), sha256: sha, bytes: junk.len() as u64 };
    p.pictures[0] = junk;
    p.seal();
    assert!(Pack::from_zip(&zip_of(&p), &TakeAll).is_err());

    // A picture named with a path.
    let mut p = good.clone();
    p.manifest.pictures[0].file = "../evil.png".into();
    p.seal();
    assert!(Pack::from_zip(&zip_of(&p), &TakeAll).is_err());

    // A file the manifest doesn't list, or a path in the zip.
    for extra in ["notes/9999.md", "../outside.txt", "pictures/../../x.png", "/etc/x"] {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut src = zip::ZipArchive::new(std::io::Cursor::new(zip_of(&good))).unwrap();
        for i in 0..src.len() {
            z.raw_copy_file(src.by_index(i).unwrap()).unwrap();
        }
        z.start_file(extra, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, b"x").unwrap();
        let bytes = z.finish().unwrap().into_inner();
        assert!(matches!(Pack::from_zip(&bytes, &TakeAll), Err(PackError::Invalid(_))), "{extra} was taken");
    }

    // A note over its limit.
    let mut p = good.clone();
    p.notes[1] = "x".repeat(learning_skills_packs::MAX_NOTE_BYTES as usize + 1);
    p.seal();
    assert!(matches!(Pack::from_zip(&zip_of(&p), &TakeAll), Err(PackError::TooBig(_))));

    // Not a zip at all.
    assert!(Pack::from_zip(b"PK\x03\x04 nope", &TakeAll).is_err());

    // And import checks too, whatever it's given.
    let mut p = good.clone();
    p.notes[0].push('!');
    let (mut lib, assets, _, _) = downloader("tamper-d");
    let n = lib.len();
    assert!(import(&mut lib, &p, None, &assets, DAY, None).is_err());
    untouched(&lib, n, &assets);
    assert_eq!(import(&mut lib, &good, Some(DocId(999)), &assets, DAY, None), Err(PackError::NoSuchNote));
    untouched(&lib, n, &assets);
}

/// A zip of `pack` whose first picture is `bytes`, deflated, and listed
/// with `listed` as its size: what a crafted pack can claim.
fn with_first_picture(pack: &Pack, bytes: &[u8], listed: u64) -> (Vec<u8>, String) {
    let sha = learning_skills_store::assets::sha256_hex(bytes);
    let mut p = pack.clone();
    p.manifest.pictures[0] = learning_skills_packs::PictureEntry { file: format!("{}.png", &sha[..32]), sha256: sha, bytes: listed };
    p.seal();
    let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file("pack.json", deflate).unwrap();
    std::io::Write::write_all(&mut z, &serde_json::to_vec(&p.manifest).unwrap()).unwrap();
    for (n, md) in p.manifest.notes.iter().zip(&p.notes) {
        z.start_file(format!("notes/{}", n.file), deflate).unwrap();
        std::io::Write::write_all(&mut z, md.as_bytes()).unwrap();
    }
    for (i, (e, b)) in p.manifest.pictures.iter().zip(&p.pictures).enumerate() {
        z.start_file(format!("pictures/{}", e.file), deflate).unwrap();
        std::io::Write::write_all(&mut z, if i == 0 { bytes } else { b }).unwrap();
    }
    (z.finish().unwrap().into_inner(), p.manifest.pictures[0].file.clone())
}

/// A picture's preview reads no more than a picture may be, whatever the
/// pack's own listing claims: a deflate bomb listed at its full size, and
/// a size that would overflow, are refused before anything is inflated.
#[test]
fn a_previews_picture_is_read_only_up_to_a_pictures_limit() {
    let a = author("bomb");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let bomb = vec![0u8; 30 * 1024 * 1024];
    let (zip, file) = with_first_picture(&pack, &bomb, bomb.len() as u64);
    assert!(zip.len() < 1024 * 1024, "a bomb: {} bytes zipped", zip.len());
    assert!(matches!(Pack::picture_from_zip(&zip, &file), Err(PackError::TooBig(_))));
    assert!(matches!(Pack::from_zip(&zip, &TakeAll), Err(PackError::TooBig(_))), "the whole pack, as before");

    let (zip, file) = with_first_picture(&pack, &a.pic, u64::MAX);
    assert!(matches!(Pack::picture_from_zip(&zip, &file), Err(PackError::TooBig(_))));
}

/// `zip` with one more entry, `inside` written FIRST under `name`, a name
/// the zip already has: a reader that keeps the last copy sees the checked
/// pack, one that keeps the first sees `inside`. (zip's writer refuses a
/// repeated name, so it's written under a stand-in of the same length and
/// renamed in the bytes.)
fn with_a_second(zip: &[u8], name: &str, inside: &[u8]) -> Vec<u8> {
    let stand_in = format!("{}#", &name[..name.len() - 1]);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file(&stand_in, zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, inside).unwrap();
    let mut src = zip::ZipArchive::new(std::io::Cursor::new(zip.to_vec())).unwrap();
    for i in 0..src.len() {
        z.raw_copy_file(src.by_index(i).unwrap()).unwrap();
    }
    let mut out = z.finish().unwrap().into_inner();
    let (from, to) = (stand_in.as_bytes(), name.as_bytes());
    let mut i = 0;
    while let Some(at) = out[i..].windows(from.len()).position(|w| w == from) {
        out[i + at..i + at + to.len()].copy_from_slice(to);
        i += at + to.len();
    }
    out
}

/// A name twice in one zip is refused before anything is read, whichever
/// copy would have passed: unzip tools differ in which copy they keep, and
/// the zip is served as it was sent.
#[test]
fn a_zip_with_a_name_twice_is_refused() {
    let a = author("twice");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let zip = zip_of(&pack);
    let note = format!("notes/{}", pack.manifest.notes[0].file);
    let twice = with_a_second(&zip, &note, b"Text nobody checked.");
    assert_eq!(zip::ZipArchive::new(std::io::Cursor::new(twice.clone())).unwrap().len(), pack.manifest.notes.len() + pack.manifest.pictures.len() + 1, "the reader sees one");
    let got = Pack::from_zip(&twice, &TakeAll);
    assert!(matches!(&got, Err(PackError::Invalid(e)) if e.contains("twice")), "{:?}", got.map(|p| p.notes[0].clone()));

    let file = pack.manifest.pictures[0].file.clone();
    let twice = with_a_second(&zip, &format!("pictures/{file}"), b"<svg/>");
    let got = Pack::picture_from_zip(&twice, &file);
    assert!(matches!(&got, Err(PackError::Invalid(e)) if e.contains("twice")), "{:?}", got.map(|b| b.len()));

    // As written by this app, as before.
    assert!(Pack::from_zip(&zip, &TakeAll).is_ok());
    assert!(Pack::picture_from_zip(&zip, &file).is_ok());
}

/// The count of files is read from the zip's last record and refused
/// before the zip's directory is read: here the directory is garbage, so
/// only a count checked first says "too many files" rather than "not a
/// zip". A zip comment, or anything after the last record, is refused.
#[test]
fn too_many_files_are_refused_before_the_directory_is_read() {
    let mut end = vec![0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0];
    let n: u16 = 4000;
    end.extend_from_slice(&n.to_le_bytes());
    end.extend_from_slice(&n.to_le_bytes());
    end.extend_from_slice(&64u32.to_le_bytes());
    end.extend_from_slice(&0u32.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    let mut zip = vec![0xAB; 64];
    zip.extend_from_slice(&end);
    assert!(matches!(Pack::from_zip(&zip, &TakeAll), Err(PackError::TooBig(e)) if e.contains("files")), "{:?}", Pack::from_zip(&zip, &TakeAll).err());
    assert!(matches!(Pack::picture_from_zip(&zip, "x.png"), Err(PackError::TooBig(e)) if e.contains("files")));

    let a = author("comment");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let mut zip = zip_of(&pack);
    let at = zip.len() - 2;
    zip[at..].copy_from_slice(&3u16.to_le_bytes());
    zip.extend_from_slice(b"hi!");
    assert!(zip::ZipArchive::new(std::io::Cursor::new(zip.clone())).is_ok(), "a zip all the same");
    assert!(matches!(Pack::from_zip(&zip, &TakeAll), Err(PackError::Invalid(_))));

    // A zip64 locator just before the last record: a reader may take its
    // count from the zip64 record instead, so it's refused as zip64.
    let mut zip = zip_of(&pack);
    let end = zip.split_off(zip.len() - 22);
    zip.extend_from_slice(&[0x50, 0x4b, 0x06, 0x07]);
    zip.extend_from_slice(&[0; 16]);
    zip.extend_from_slice(&end);
    for got in [Pack::from_zip(&zip, &TakeAll).err(), Pack::picture_from_zip(&zip, &pack.manifest.pictures[0].file).err()] {
        assert!(matches!(&got, Some(PackError::Invalid(e)) if e.contains("zip64")), "{got:?}");
    }
}

/// A link left in the downloader's pictures folder under a pack
/// picture's name, pointing outside it at nothing yet, is never written
/// through: nothing appears outside the folder.
#[cfg(unix)]
#[test]
fn a_dangling_link_in_the_pictures_folder_is_never_written_through() {
    let a = author("link-a");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let (mut lib, assets, _, _) = downloader("link-d");
    std::fs::create_dir_all(&assets).unwrap();
    let outside = assets.parent().unwrap().join("outside-the-folder.png");
    let _ = std::fs::remove_file(&outside);
    std::os::unix::fs::symlink(&outside, assets.join(&pack.manifest.pictures[0].file)).unwrap();
    let _ = import(&mut lib, &pack, None, &assets, DAY, None);
    assert!(!outside.exists(), "written through the link");
    assert_eq!(learning_skills_store::assets::path_in(&assets, &pack.manifest.pictures[0].file), None, "path_in refuses it");
}

/// A picture whose pack name is taken by another of the downloader's
/// files is stored under its full hash; the same picture is reused.
#[test]
fn a_picture_never_overwrites_one_of_the_downloaders() {
    let a = author("pics");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let (mut lib, assets, _, _) = downloader("pics-d");
    std::fs::create_dir_all(&assets).unwrap();
    let name = pack.manifest.pictures[0].file.clone();
    let mine = png(3, 3, 5);
    std::fs::write(assets.join(&name), &mine).unwrap();
    let got = import(&mut lib, &pack, None, &assets, DAY, None).unwrap();
    assert_eq!(std::fs::read(assets.join(&name)).unwrap(), mine, "the downloader's file is untouched");
    assert_ne!(got.pictures[0], name);
    assert_eq!(std::fs::read(assets.join(&got.pictures[0])).unwrap(), a.pic);
    // Again: the same picture, the same file, nothing new.
    let again = import(&mut lib, &pack, None, &assets, DAY, None).unwrap();
    assert_eq!(again.pictures, got.pictures);
    assert_eq!(std::fs::read_dir(&assets).unwrap().count(), 2);
}

#[test]
fn the_scan_finds_what_may_be_private_and_not_dates() {
    let a = author("scan");
    let mut pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    pack.notes[1] = [
        "Mail me at sam.smith@example.org.",
        "Call +31 6 1234 5678 or 020-123 4567.",
        "Shared at https://example.org/doc?token=abcdef123456 today.",
        "Pay NL91 ABNA 0417 1643 00 please.",
        "Ask @samsmith on the forum.",
        "Saved in /Users/sam/Documents/notes.txt",
        "On 2026-12-20, 1/2 of 1234 is 617.",
        "![](pictures/14392d789ee78d04406483986e49e535.png) and build a1234567890b, then call 06-12345678.",
    ]
    .join("\n\n");
    pack.seal();
    let f = scan(&pack);
    let kinds = |line: usize| -> Vec<FindingKind> { f.iter().filter(|x| x.key == "p2" && x.line == line).map(|x| x.kind).collect() };
    assert_eq!(kinds(1), [FindingKind::Email]);
    assert_eq!(kinds(3), [FindingKind::Phone, FindingKind::Phone]);
    assert_eq!(kinds(5), [FindingKind::TokenLink]);
    assert_eq!(kinds(7), [FindingKind::Iban]);
    assert_eq!(kinds(9), [FindingKind::Handle]);
    assert_eq!(kinds(11), [FindingKind::LocalPath]);
    assert_eq!(kinds(13), [], "a date and small numbers aren't private");
    // Digits inside a picture's hash name or a longer word aren't a phone
    // number; the real one after them is.
    assert_eq!(f.iter().filter(|x| x.key == "p2" && x.line == 15).map(|x| x.text.as_str()).collect::<Vec<_>>(), ["06-12345678"]);
    assert!(f.iter().find(|x| x.kind == FindingKind::Email).unwrap().text == "sam.smith@example.org");
}

#[test]
fn the_packs_own_text_is_checked() {
    let a = author("meta");
    for change in [
        |m: &mut Meta| m.licence = "MIT".into(),
        |m: &mut Meta| m.subject = "astrology".into(),
        |m: &mut Meta| m.title = "two\nlines".into(),
        |m: &mut Meta| m.title = " ".into(),
        |m: &mut Meta| m.tags = (0..6).map(|i| i.to_string()).collect(),
        |m: &mut Meta| m.language = "../x".into(),
    ] {
        let mut m = meta();
        change(&mut m);
        assert!(build(&a.lib, a.root, &a.assets, m).is_err());
    }
    assert_eq!(build(&a.lib, DocId(999), &a.assets, meta()).err(), Some(PackError::NoSuchNote));
}


/// One picture read from a pack's zip, for a preview's thumbnail: only a
/// picture the pack lists, only up to its listed size, and only if its
/// hash is right. The rest of the zip isn't read.
#[test]
fn one_picture_is_read_from_the_zip_and_checked() {
    let a = author("one-picture");
    let pack = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let zip = zip_of(&pack);
    let file = pack.manifest.pictures[0].file.clone();
    assert_eq!(Pack::picture_from_zip(&zip, &file).unwrap(), a.pic);

    // Names it doesn't list, or paths.
    for name in ["0001.md", "../pack.json", "nope.png", "", &format!("../pictures/{file}")] {
        assert!(matches!(Pack::picture_from_zip(&zip, name), Err(PackError::Invalid(_))), "{name:?} was read");
    }

    // The picture swapped in the zip, its listing unchanged: refused.
    let other = png(8, 6, 10);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut src = zip::ZipArchive::new(std::io::Cursor::new(zip.clone())).unwrap();
    for i in 0..src.len() {
        let f = src.by_index(i).unwrap();
        if f.name() == format!("pictures/{file}") {
            drop(f);
            z.start_file(format!("pictures/{file}"), zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, &other).unwrap();
        } else {
            z.raw_copy_file(f).unwrap();
        }
    }
    let swapped = z.finish().unwrap().into_inner();
    assert!(matches!(Pack::picture_from_zip(&swapped, &file), Err(PackError::Invalid(e)) if e.contains("hash")));

    // Not a zip.
    assert!(Pack::picture_from_zip(b"PK\x03\x04 nope", &file).is_err());
}

/// The hash is the content only: `pack.json` holds no id or version (the
/// server keeps those apart), so the hash the author previews is the one
/// stored and the one a downloader checks. A copy from a file says no
/// version.
#[test]
fn the_hash_is_the_content_and_nothing_the_server_adds() {
    let a = author("content");
    let one = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let two = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    assert_eq!(one.manifest.sha256, two.manifest.sha256, "the same notes, the same hash");
    let json: serde_json::Value = serde_json::to_value(&one.manifest).unwrap();
    for key in ["id", "version"] {
        assert!(json.get(key).is_none(), "{key} in pack.json");
    }
    // A pack.json that carries them is refused (format 1 has none).
    let mut v = json.clone();
    v["id"] = "pk_1".into();
    v["version"] = 2.into();
    assert!(serde_json::from_value::<learning_skills_packs::Manifest>(v).is_err());

    let (mut lib, assets, _, _) = downloader("content-d");
    let got = import(&mut lib, &one, None, &assets, DAY, None).unwrap();
    let root = texts(&lib, got.root);
    assert_eq!(root.last().unwrap(), "From \u{201C}Fractions\u{201D} by Sam. Licence: CC BY 4.0. Downloaded 20 December 2026.");
}

/// A refusal shown in the app repeats a pack's own words only quoted, so
/// a stranger's pack can't put a line break or a right-to-left override
/// into the app's sentence.
#[test]
fn a_refusal_quotes_the_packs_own_words() {
    let a = author("quoted");
    let good = build(&a.lib, a.root, &a.assets, meta()).unwrap().pack;
    let odd = "x\u{202E}gnp.exe\nok";
    let cases: Vec<(&str, Box<dyn Fn(&mut Pack)>)> = vec![
        ("subject", Box::new(move |p: &mut Pack| p.manifest.meta.subject = odd.into())),
        ("language", Box::new(move |p: &mut Pack| p.manifest.meta.language = odd.into())),
        ("licence", Box::new(move |p: &mut Pack| p.manifest.meta.licence = odd.into())),
        ("a parent", Box::new(move |p: &mut Pack| p.manifest.notes[2].parent = Some(odd.into()))),
        ("a picture with no extension", Box::new(move |p: &mut Pack| p.manifest.pictures[0].file = odd.replace('.', "_"))),
        ("a picture not named by its hash", Box::new(move |p: &mut Pack| p.manifest.pictures[0].file = format!("{odd}.png"))),
    ];
    for (what, change) in cases {
        let mut p = good.clone();
        change(&mut p);
        p.seal();
        let e = Pack::from_zip(&zip_of(&p), &TakeAll).map(|_| ()).unwrap_err().to_string();
        assert!(!e.contains('\u{202E}') && !e.contains('\n'), "{what}: {e:?}");
        assert!(e.contains("\\u{202e}"), "{what}: still says which: {e:?}");
    }
}
