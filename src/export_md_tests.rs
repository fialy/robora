//! The export's writer (export-markdown.md §7), in temp folders, on
//! made-up libraries only.

use super::*;
use learning_skills_core::Library;
use learning_skills_core::format::export::{self, ASSETS, Ask, Copy, Links};
use learning_skills_core::format::markdown::from_markdown;
use std::os::unix::fs::symlink;

/// A temp folder of the test's own, emptied first.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsx-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

/// The app's own folders, made up: `assets/` with a picture, `audio/`
/// with a recording; and a secret outside both.
struct App {
    assets: PathBuf,
    audio: PathBuf,
    secret: PathBuf,
}

fn app(base: &Path) -> App {
    let app = App { assets: base.join("app/assets"), audio: base.join("app/audio"), secret: base.join("elsewhere/secret.png") };
    fs::create_dir_all(&app.assets).unwrap();
    fs::create_dir_all(&app.audio).unwrap();
    fs::create_dir_all(app.secret.parent().unwrap()).unwrap();
    fs::write(app.assets.join("3fa2c1-cell.png"), b"cell picture").unwrap();
    fs::write(app.audio.join("rec1.m4a"), b"recording").unwrap();
    fs::write(&app.secret, b"SECRET KEY").unwrap();
    symlink(&app.secret, app.assets.join("link-out.png")).unwrap();
    app
}

fn plan_of(lib: &Library, root: learning_skills_core::DocId, with_children: bool, app: &App, assets: &str) -> Plan {
    let locked = |_| false;
    let uid = |_| None;
    let source = |k: &BlockKind| source_for(k, &app.assets, &app.audio);
    export::plan(&Ask { lib, root, with_children, links: Links::Standard, include_locked: false, locked: &locked, uid: &uid, source: &source, assets }).unwrap()
}

/// Every file under `dir`, relative, sorted.
fn listing(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if fs::symlink_metadata(&p).unwrap().is_dir() {
                walk(base, &p, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn only_files_inside_the_apps_own_folders_may_be_copied() {
    let base = scratch("sources");
    let a = app(&base);
    let img = |src: &str| BlockKind::Image { src: src.into(), alt: None, width: None };
    let rec = |src: &str| BlockKind::Audio { src: src.into(), duration_s: 1.0 };
    let ok = |k: BlockKind| source_for(&k, &a.assets, &a.audio).map(|s| s.name);
    assert_eq!(ok(img("3fa2c1-cell.png")), Some("3fa2c1-cell.png".into()));
    assert_eq!(ok(img(a.assets.join("3fa2c1-cell.png").to_str().unwrap())), Some("3fa2c1-cell.png".into()));
    assert_eq!(ok(rec(a.audio.join("rec1.m4a").to_str().unwrap())), Some("rec1.m4a".into()));
    for (what, k) in [
        ("a path outside", img(a.secret.to_str().unwrap())),
        ("a name climbing out", img("../../elsewhere/secret.png")),
        ("a link in assets/ leading out", img("link-out.png")),
        ("a link in assets/ by its path", img(a.assets.join("link-out.png").to_str().unwrap())),
        ("a recording outside audio/", rec(a.secret.to_str().unwrap())),
        ("a recording that's a picture in assets/", rec(a.assets.join("3fa2c1-cell.png").to_str().unwrap())),
        ("one that isn't there", img("missing.png")),
        ("a web picture", img("https://example.org/x.png")),
        ("a file block outside", BlockKind::File { path: a.secret.to_str().unwrap().into(), name: "s".into() }),
    ] {
        assert_eq!(ok(k), None, "{what}");
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_tree_goes_into_a_new_folder_with_its_copies_and_nothing_else() {
    let base = scratch("tree");
    let a = app(&base);
    let mut lib = Library::new();
    let root = lib.create_note("Biology", None).unwrap();
    let g = lib.create_note("Genetics", Some(root)).unwrap();
    let dna = lib.create_note("DNA", Some(g)).unwrap();
    lib.get_mut(root).unwrap().blocks = from_markdown(&format!("![](3fa2c1-cell.png)\n\n![](link-out.png)\n\n![]({})", a.secret.display()));
    lib.get_mut(dna).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    {
        let d = lib.get_mut(dna).unwrap();
        d.blocks.push(learning_skills_core::Block::new(learning_skills_core::BlockId(7), BlockKind::Audio { src: a.audio.join("rec1.m4a").display().to_string(), duration_s: 12.0 }));
    }
    let out = base.join("picked");
    fs::create_dir(&out).unwrap();
    // A folder of that name is there already: left as it was.
    fs::create_dir(out.join("Biology")).unwrap();
    fs::write(out.join("Biology/keep.txt"), b"mine").unwrap();
    let plan = plan_of(&lib, root, true, &a, ASSETS);
    let s = write_tree(&plan, &out).unwrap();
    assert_eq!(s.at, out.join("Biology 2"));
    assert_eq!((s.files, s.copied, s.not_copied.len()), (3, 2, 0));
    assert_eq!(listing(&out.join("Biology 2")), ["Biology.md", "Genetics/DNA.md", "Genetics/Genetics.md", "assets/3fa2c1-cell.png", "assets/rec1.m4a"]);
    assert_eq!(fs::read(out.join("Biology 2/assets/3fa2c1-cell.png")).unwrap(), b"cell picture");
    assert_eq!(listing(&out.join("Biology")), ["keep.txt"]);
    assert_eq!(fs::read(out.join("Biology/keep.txt")).unwrap(), b"mine");
    // Nothing of the secret: not copied, and its path not written.
    let all: String = listing(&out).iter().filter_map(|f| fs::read_to_string(out.join(f)).ok()).collect();
    assert!(!all.contains("SECRET") && !all.contains("elsewhere"), "{all}");
    assert!(fs::read_to_string(out.join("Biology 2/Biology.md")).unwrap().contains("link-out.png (not exported)"));
    assert_eq!(plan.not_copied.len(), 2);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_file_thats_there_or_a_link_in_its_place_is_never_written() {
    let base = scratch("no-overwrite");
    let target = base.join("target.txt");
    fs::write(&target, b"untouched").unwrap();
    let plan = Plan { files: vec![export::File { path: "a.md".into(), text: "new".into() }], ..Plan::default() };
    // A file that's there.
    let root = base.join("one");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.md"), b"old").unwrap();
    assert!(write_into(&plan, &root, &mut Summary::default(), &mut Made::default(), &Run::default()).is_err());
    assert_eq!(fs::read(root.join("a.md")).unwrap(), b"old");
    // A link in its place: not followed.
    let root = base.join("two");
    fs::create_dir(&root).unwrap();
    symlink(&target, root.join("a.md")).unwrap();
    assert!(write_into(&plan, &root, &mut Summary::default(), &mut Made::default(), &Run::default()).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"untouched");
    // A folder that's there, or a link to one, where the plan makes one.
    let deep = Plan { files: vec![export::File { path: "sub/a.md".into(), text: "new".into() }], ..Plan::default() };
    let root = base.join("three");
    fs::create_dir(&root).unwrap();
    symlink(&base, root.join("sub")).unwrap();
    assert!(write_into(&deep, &root, &mut Summary::default(), &mut Made::default(), &Run::default()).is_err());
    assert!(!base.join("a.md").exists(), "written through the link");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_plan_naming_a_path_outside_the_export_writes_nothing() {
    let base = scratch("outside");
    let root = base.join("root");
    fs::create_dir(&root).unwrap();
    for bad in ["../escape.md", "a/../../escape.md", ".hidden.md", "/abs.md", "a\\b.md"] {
        let plan = Plan { files: vec![export::File { path: bad.into(), text: "x".into() }], ..Plan::default() };
        assert!(write_into(&plan, &root, &mut Summary::default(), &mut Made::default(), &Run::default()).is_err(), "{bad}");
    }
    assert_eq!(listing(&base), Vec::<String>::new());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_copy_from_a_link_or_into_a_folder_this_export_didnt_make_is_left_out() {
    let base = scratch("copies");
    let a = app(&base);
    let root = base.join("root");
    fs::create_dir(&root).unwrap();
    let plan = Plan {
        files: vec![export::File { path: "a.md".into(), text: "x".into() }],
        copies: vec![
            Copy { from: a.assets.join("link-out.png").display().to_string(), to: "assets/link-out.png".into() },
            Copy { from: a.assets.join("3fa2c1-cell.png").display().to_string(), to: "assets/3fa2c1-cell.png".into() },
        ],
        ..Plan::default()
    };
    let mut s = Summary::default();
    write_into(&plan, &root, &mut s, &mut Made::default(), &Run::default()).unwrap();
    assert_eq!((s.copied, s.not_copied.as_slice()), (1, ["link-out.png".to_string()].as_slice()));
    assert!(!fs::read(root.join("assets/3fa2c1-cell.png")).unwrap().is_empty());
    assert!(!root.join("assets/link-out.png").exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn one_note_goes_where_the_dialog_said_with_a_new_assets_folder() {
    let base = scratch("one");
    let a = app(&base);
    let mut lib = Library::new();
    let id = lib.create_note("Biology", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let out = base.join("picked");
    fs::create_dir(&out).unwrap();
    let file = out.join("Biology.md");
    assert_eq!(free_assets_name(&file), "assets");
    // His `assets/` is there: the next free name, and his left alone.
    fs::create_dir(out.join("assets")).unwrap();
    fs::write(out.join("assets/his.png"), b"his").unwrap();
    let name = free_assets_name(&file);
    assert_eq!(name, "Biology assets");
    let plan = plan_of(&lib, id, false, &a, &name);
    let s = write_one(&plan, &file).unwrap();
    assert_eq!((s.files, s.copied), (1, 1));
    assert!(fs::read_to_string(&file).unwrap().contains("](<Biology assets/3fa2c1-cell.png>)"));
    assert_eq!(listing(&out.join("assets")), ["his.png"]);
    assert_eq!(listing(&out.join("Biology assets")), ["3fa2c1-cell.png"]);
    fs::create_dir(out.join("Biology assets 2")).unwrap();
    assert_eq!(free_assets_name(&file), "Biology assets 3");
    // The folder the plan names appeared meanwhile: refused, not shared.
    assert!(write_one(&plan, &file).is_err());
    assert_eq!(listing(&out.join("Biology assets")), ["3fa2c1-cell.png"]);
    // The dialog's path a link: not followed.
    let target = base.join("target.md");
    fs::write(&target, b"untouched").unwrap();
    let linked = out.join("Linked.md");
    symlink(&target, &linked).unwrap();
    let bare = Plan { files: plan.files.clone(), ..Plan::default() };
    assert!(write_one(&bare, &linked).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"untouched");
    // …and with copies: the folder it made for them goes again.
    let mut moved = plan.clone();
    for c in &mut moved.copies {
        c.to = c.to.replacen("Biology assets/", "Linked assets/", 1);
    }
    assert!(write_one(&moved, &linked).is_err());
    assert!(!out.join("Linked assets").exists(), "an empty folder left behind");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_tree_export_needs_a_folder_name_of_its_own() {
    let base = scratch("no-folder");
    for folder in ["", ".", "..", ".hidden", "a/b", "a\\b"] {
        let plan = Plan { folder: folder.into(), files: vec![export::File { path: "a.md".into(), text: "x".into() }], ..Plan::default() };
        assert!(write_tree(&plan, &base).is_err(), "{folder:?}");
    }
    assert_eq!(listing(&base), Vec::<String>::new());
    let _ = fs::remove_dir_all(&base);
}

/// A whole library exported and read back: every note's file has its slug,
/// its text and its pictures' bytes, and every link, followed from the
/// file it's in, reaches the file of the note it named (a block link to
/// a file that has that block's anchor). Both link styles.
#[test]
fn an_export_read_back_has_the_notes_their_links_and_their_pictures() {
    for links in [Links::Standard, Links::Wiki] {
        let base = scratch(&format!("round-trip-{links:?}"));
        let a = app(&base);
        fs::write(a.assets.join("b7-graph.svg"), b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        let mut lib = Library::new();
        let root = lib.create_note("Biology", None).unwrap();
        let cells = lib.create_note("Cells", Some(root)).unwrap();
        let genetics = lib.create_note("Genetics", Some(root)).unwrap();
        let dna = lib.create_note("DNA", Some(genetics)).unwrap();
        let twin = lib.create_note("Cells", Some(genetics)).unwrap();
        let slug = |id| lib.slug(id).unwrap().to_string();
        let (sc, sd, st, sg) = (slug(cells), slug(dna), slug(twin), slug(genetics));
        lib.get_mut(cells).unwrap().blocks = from_markdown("Small parts.\n\nThe membrane holds them. ^m1\n\n![a cell](3fa2c1-cell.png)\n\n| a | b |\n|---|---|\n| 1 | 2 |");
        lib.get_mut(dna).unwrap().blocks = from_markdown(&format!(
            "# Strands\n\nSee [[{sc}]], [[{sc}#^m1|the membrane]], [[{st}|the other Cells]] and [[{sg}]].\n\n- one\n  - nested\n\n```\nlet a = `b`;\n```\n\nمرحبا بالعالم\n\n![](b7-graph.svg)"
        ));
        lib.get_mut(twin).unwrap().blocks = from_markdown(&format!("Back to [[{sd}]]."));
        lib.get_mut(root).unwrap().blocks = from_markdown("The top.");
        let locked = |_| false;
        let uid = |id: learning_skills_core::DocId| Some(format!("uid-{}", id.0));
        let source = |k: &BlockKind| source_for(k, &a.assets, &a.audio);
        let plan = export::plan(&Ask { lib: &lib, root, with_children: true, links, include_locked: false, locked: &locked, uid: &uid, source: &source, assets: ASSETS }).unwrap();
        let out = base.join("out");
        fs::create_dir_all(&out).unwrap();
        let done = write_tree(&plan, &out).unwrap();
        assert!(done.not_copied.is_empty(), "{:?}", done.not_copied);
        let top = out.join(&plan.folder);

        // Each file: its front matter's slug and uid, and its body.
        let mut bodies = std::collections::HashMap::new();
        for f in &plan.files {
            let text = fs::read_to_string(top.join(&f.path)).unwrap();
            let rest = text.strip_prefix("---\n").expect("front matter");
            let (head, body) = rest.split_once("\n---\n").expect("front matter's end");
            let field = |k: &str| head.lines().find_map(|l| l.strip_prefix(&format!("{k}: "))).map(|v| v.trim_matches('"').to_string());
            let s = field("slug").expect("a slug");
            let id = lib.id_for_slug(&s).expect("a note's slug");
            assert_eq!(field("uid"), Some(format!("uid-{}", id.0)));
            bodies.insert(id, (f.path.clone(), body.to_string()));
        }
        assert_eq!(bodies.len(), 5, "{links:?}");

        let mut pictures = 0;
        for (&id, (path, body)) in &bodies {
            let back = from_markdown(body);
            // The text, block by block, in order (links' shown words kept).
            let alnum = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
            let all: String = back.iter().flat_map(|b| std::iter::once(b).chain(b.children.iter())).map(|b| alnum(&b.text.text)).collect();
            let mut at = 0;
            for b in &lib.get(id).unwrap().blocks {
                let words = alnum(&b.text.text);
                let Some(i) = all[at..].find(&words) else { panic!("{links:?} {path}: {:?} not in order in {body}", b.text.text) };
                at += i + words.len();
            }
            // Every link reaches the note it named.
            let dir = Path::new(path).parent().unwrap_or(Path::new(""));
            // Every picture, followed from this file, is the copy.
            for b in back.iter().flat_map(|b| std::iter::once(b).chain(b.children.iter())) {
                if let BlockKind::Image { src, .. } = &b.kind {
                    let at = match links {
                        Links::Standard => normal(&dir.join(src)),
                        Links::Wiki => normal(Path::new(src)),
                        Links::Pdf => unreachable!("a Markdown export"),
                    };
                    let name = Path::new(src).file_name().unwrap();
                    assert_eq!(fs::read(top.join(&at)).ok(), fs::read(a.assets.join(name)).ok(), "{links:?} {path}: {src}");
                    pictures += 1;
                }
            }
            for b in back.iter().flat_map(|b| std::iter::once(b).chain(b.children.iter())) {
                for (_, m) in b.text.spans() {
                    let Some(url) = &m.link else { continue };
                    let (file, anchor) = url.split_once('#').map_or((url.as_str(), None), |(f, a)| (f, Some(a)));
                    let target = match links {
                        Links::Standard => normal(&dir.join(file.trim_start_matches('<').trim_end_matches('>'))),
                        Links::Wiki => normal(Path::new(&format!("{}.md", file.trim_start_matches("note:")))),
                        Links::Pdf => unreachable!("a Markdown export"),
                    };
                    let reached = bodies.iter().find(|(_, (p, _))| Path::new(p) == target).map(|(&i, _)| i);
                    assert!(reached.is_some(), "{links:?} {path}: {url} reaches no file ({target:?})");
                    if let Some(a) = anchor.and_then(|a| a.strip_prefix('^')) {
                        assert!(bodies[&reached.unwrap()].1.contains(&format!(" ^{a}")), "{links:?} {url}: no anchor");
                    }
                }
            }
        }
        assert_eq!(pictures, 2, "{links:?}: both pictures read back as pictures");
        // The pictures, byte for byte.
        assert_eq!(fs::read(top.join("assets/3fa2c1-cell.png")).unwrap(), b"cell picture");
        assert_eq!(fs::read(top.join("assets/b7-graph.svg")).unwrap(), fs::read(a.assets.join("b7-graph.svg")).unwrap());
        let _ = fs::remove_dir_all(&base);
    }
}

/// `a/b/../c` as `a/c`.
fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Odd content, exported as one note and read back: a code block with
/// fences and backticks in it, right-to-left text, nested lists, a table
/// with a pipe in a cell, an SVG and a recording; the same text and kinds
/// come back, and the copies are byte for byte.
#[test]
fn odd_content_comes_back_as_it_was() {
    use learning_skills_core::{Block, BlockId, RichText};
    let base = scratch("odd");
    let a = app(&base);
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><text>\xd9\x85</text></svg>".to_vec();
    fs::write(a.assets.join("b7-graph.svg"), &svg).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("Odd", None).unwrap();
    let mut code = Block::new(BlockId(1), BlockKind::Code { lang: Some("rust".into()) });
    code.text = RichText::plain("let fence = \"```\";\nlet tick = '`';\n````\nnot the end");
    let mut rtl = Block::new(BlockId(2), BlockKind::Text);
    rtl.text = RichText::plain("مرحبا بالعالم — שלום");
    let mut blocks = vec![code, rtl];
    blocks.extend(from_markdown("- one\n  - two\n    - three\n1. first\n2. second\n\n| a | b |\n|---|---|\n| x \\| y | 2 |\n\n![graph](b7-graph.svg)"));
    let mut rec = Block::new(BlockId(3), BlockKind::Audio { src: a.audio.join("rec1.m4a").display().to_string(), duration_s: 12.0 });
    rec.text = RichText::default();
    blocks.push(rec);
    lib.get_mut(id).unwrap().blocks = blocks.clone();
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let file = out.join("Odd.md");
    let assets = free_assets_name(&file);
    let plan = plan_of(&lib, id, false, &a, &assets);
    let done = write_one(&plan, &file).unwrap();
    assert!(done.not_copied.is_empty(), "{:?}", done.not_copied);
    let text = fs::read_to_string(&file).unwrap();
    let body = text.splitn(3, "---\n").nth(2).expect("front matter");
    // `# Title` first (§1), then the blocks.
    let body = body.strip_prefix("# Odd\n\n").unwrap_or_else(|| panic!("the title first: {body}"));
    let back = from_markdown(body);
    let kinds = |bs: &[learning_skills_core::Block]| bs.iter().map(|b| std::mem::discriminant(&b.kind)).collect::<Vec<_>>();
    let texts = |bs: &[learning_skills_core::Block]| bs.iter().map(|b| (b.text.text.clone(), b.depth)).collect::<Vec<_>>();
    // All but the recording, which comes back as a link to its copy.
    let (want, rec) = blocks.split_at(blocks.len() - 1);
    let (got, link) = back.split_at(back.len() - 1);
    assert_eq!(kinds(got), kinds(want), "{body}");
    assert_eq!(texts(got), texts(want), "{body}");
    match (&want.iter().find(|b| matches!(b.kind, BlockKind::Table(_))).unwrap().kind, &got.iter().find(|b| matches!(b.kind, BlockKind::Table(_))).unwrap().kind) {
        (BlockKind::Table(w), BlockKind::Table(g)) => assert_eq!(
            w.rows.iter().map(|r| r.iter().map(|c| c.text.text.clone()).collect::<Vec<_>>()).collect::<Vec<_>>(),
            g.rows.iter().map(|r| r.iter().map(|c| c.text.text.clone()).collect::<Vec<_>>()).collect::<Vec<_>>()
        ),
        _ => unreachable!(),
    }
    assert!(matches!(&got.iter().find(|b| matches!(b.kind, BlockKind::Image { .. })).unwrap().kind, BlockKind::Image { src, .. } if *src == format!("{assets}/b7-graph.svg")));
    assert_eq!(fs::read(out.join(&assets).join("b7-graph.svg")).unwrap(), svg);
    let url = link[0].text.spans().find_map(|(_, m)| m.link.clone()).unwrap_or_else(|| panic!("the recording's link: {body}"));
    assert_eq!(fs::read(out.join(url.trim_start_matches('<').trim_end_matches('>'))).unwrap(), b"recording");
    let _ = rec;
    let _ = fs::remove_dir_all(&base);
}

/// A tree's picked folder, with things of his in it already, and an
/// export that's stopped at every point it can be (a Cancel, or a full
/// disk): the folder is exactly as it was each time.
#[test]
fn a_stopped_or_failed_export_leaves_the_picked_folder_as_it_was() {
    let base = scratch("stop");
    let a = app(&base);
    let mut lib = Library::new();
    let root = lib.create_note("Biology", None).unwrap();
    let cells = lib.create_note("Cells", Some(root)).unwrap();
    lib.get_mut(cells).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let g = lib.create_note("Genetics", Some(root)).unwrap();
    lib.create_note("DNA", Some(g)).unwrap();
    let plan = plan_of(&lib, root, true, &a, ASSETS);
    let picked = base.join("picked");
    fs::create_dir_all(picked.join("Biology")).unwrap();
    fs::write(picked.join("Biology/mine.txt"), b"his").unwrap();
    fs::write(picked.join("notes.md"), b"his too").unwrap();
    let before = with_folders(&picked);
    // 4 files, 1 copy, the summary: 6 points to stop at.
    for (stop_at, kind) in (1..=6).flat_map(|n| [(n, io::ErrorKind::Interrupted), (n, io::ErrorKind::StorageFull)]) {
        let asked = std::cell::Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            if asked.get() == stop_at { Err(io::Error::from(kind)) } else { Ok(()) }
        };
        let r = write_tree_with(&plan, &picked, &Run { go_on: &go_on, summary: Some((Links::Standard, 0)), ..Run::default() });
        assert_eq!(r.map(|_| ()).map_err(|e| e.kind()), Err(kind), "stopped at {stop_at}");
        assert_eq!(with_folders(&picked), before, "stopped at {stop_at} ({kind:?})");
        assert_eq!(fs::read(picked.join("Biology/mine.txt")).unwrap(), b"his");
        assert!(!picked.join("Biology 2").exists(), "{stop_at}");
    }
    let _ = fs::remove_dir_all(&base);
}

/// A file someone puts into the new folder while it's written stays when
/// the export is stopped, and so does the folder holding it.
#[test]
fn a_file_put_into_the_export_meanwhile_survives_a_stop() {
    let base = scratch("stop-theirs");
    let a = app(&base);
    let mut lib = Library::new();
    let root = lib.create_note("Biology", None).unwrap();
    let cells = lib.create_note("Cells", Some(root)).unwrap();
    lib.get_mut(cells).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let plan = plan_of(&lib, root, true, &a, ASSETS);
    let picked = base.join("picked");
    fs::create_dir_all(&picked).unwrap();
    let asked = std::cell::Cell::new(0);
    let go_on = || {
        asked.set(asked.get() + 1);
        match asked.get() {
            // Before the copy: the assets folder is there by now.
            3 => {
                fs::write(picked.join("Biology/theirs.txt"), b"theirs").unwrap();
                fs::write(picked.join("Biology/assets/theirs.png"), b"theirs").unwrap();
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
            _ => Ok(()),
        }
    };
    assert!(write_tree_with(&plan, &picked, &Run { go_on: &go_on, summary: None, ..Run::default() }).is_err());
    assert_eq!(with_folders(&picked), ["Biology/", "Biology/assets/", "Biology/assets/theirs.png", "Biology/theirs.txt"]);
    let _ = fs::remove_dir_all(&base);
}

/// One note stopped before its file: the file he chose (there already)
/// is as it was, and the copies' folder made for it is gone.
#[test]
fn one_note_stopped_leaves_his_file_as_it_was() {
    let base = scratch("stop-one");
    let a = app(&base);
    let mut lib = Library::new();
    let id = lib.create_note("Cells", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let file = out.join("Cells.md");
    fs::write(&file, b"his old text").unwrap();
    let plan = plan_of(&lib, id, false, &a, &free_assets_name(&file));
    let before = with_folders(&out);
    // 1: before the copy; 2: before the note's file; 3: written, before
    // it takes his file's place.
    for stop_at in 1..=3 {
        let asked = std::cell::Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            if asked.get() == stop_at { Err(io::Error::from(io::ErrorKind::Interrupted)) } else { Ok(()) }
        };
        assert!(write_one_with(&plan, &file, &Run { go_on: &go_on, summary: None, ..Run::default() }).is_err());
        assert_eq!(with_folders(&out), before, "{stop_at}");
        assert_eq!(fs::read(&file).unwrap(), b"his old text");
    }
    let _ = fs::remove_dir_all(&base);
}

/// A tree's `Export summary.txt`: at its root, with the counts and the
/// tree, and no path from outside the export.
#[test]
fn a_tree_export_has_its_summary_file() {
    let base = scratch("summary-file");
    let a = app(&base);
    let mut lib = Library::new();
    let root = lib.create_note("Biology", None).unwrap();
    let cells = lib.create_note("Cells", Some(root)).unwrap();
    lib.get_mut(cells).unwrap().blocks = from_markdown(&format!("![](3fa2c1-cell.png)\n\n![]({})", a.secret.display()));
    let plan = plan_of(&lib, root, true, &a, ASSETS);
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    write_tree_with(&plan, &out, &Run { go_on: &|| Ok(()), summary: Some((Links::Wiki, 1_766_448_000)), ..Run::default() }).unwrap();
    let text = fs::read_to_string(out.join("Biology").join(export::SUMMARY_FILE)).unwrap();
    assert!(text.contains("with Obsidian links") && text.contains("2 notes") && text.contains("1 picture") && text.contains("secret.png"), "{text}");
    assert!(text.ends_with("Biology\n  Cells\n"), "{text}");
    assert!(!text.contains(base.to_str().unwrap()) && !text.contains("elsewhere"), "{text}");
    let _ = fs::remove_dir_all(&base);
}

/// Every file and folder under `dir` (folders end in `/`), relative,
/// sorted: an empty folder left behind shows.
fn with_folders(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            if fs::symlink_metadata(&p).unwrap().is_dir() {
                out.push(format!("{rel}/"));
                walk(base, &p, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// One note whose name is near the longest a drive takes, beside a temp
/// file an earlier crash left: it's written, and the leftover stays.
#[test]
fn one_note_with_a_long_name_beside_a_leftover_temp_file() {
    let base = scratch("one-long");
    let a = app(&base);
    let mut lib = Library::new();
    let id = lib.create_note("Cells", None).unwrap();
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let file = out.join(format!("{}.md", "c".repeat(250)));
    fs::write(&file, b"his old text").unwrap();
    let leftover = out.join(format!(".export-{}-1.tmp", std::process::id()));
    fs::write(&leftover, b"from a crash").unwrap();
    let plan = plan_of(&lib, id, false, &a, &free_assets_name(&file));
    write_one(&plan, &file).unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains("# Cells"));
    assert_eq!(fs::read(&leftover).unwrap(), b"from a crash");
    assert_eq!(with_folders(&out).len(), 2, "{:?}", with_folders(&out));
    let _ = fs::remove_dir_all(&base);
}

/// With `assets` taken beside a note whose name is near the longest, its
/// own copies' folder still fits: the name cut at a character, then
/// " assets".
#[test]
fn a_long_names_assets_folder_still_fits() {
    let base = scratch("long-assets");
    let a = app(&base);
    let mut lib = Library::new();
    let id = lib.create_note("Cells", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let out = base.join("out");
    fs::create_dir_all(out.join("assets")).unwrap();
    let file = out.join(format!("{}.md", "é".repeat(125)));
    let assets = free_assets_name(&file);
    assert!(assets.len() + " 999".len() <= 120 && assets.ends_with(" assets"), "{} bytes", assets.len());
    assert_eq!(export::file_name(&assets), assets, "the plan keeps it as it is");
    let plan = plan_of(&lib, id, false, &a, &assets);
    let done = write_one(&plan, &file).unwrap();
    assert_eq!(done.copied, 1);
    assert_eq!(fs::read(out.join(&assets).join("3fa2c1-cell.png")).unwrap(), b"cell picture");
    // A name the plan cleans: the name checked is the one it makes.
    let file = out.join("C# notes.md");
    let cleaned = export::file_name("C# notes assets");
    assert_ne!(cleaned, "C# notes assets");
    fs::create_dir_all(out.join(&cleaned)).unwrap();
    let assets = free_assets_name(&file);
    assert_eq!(assets, format!("{cleaned} 2"));
    let plan = plan_of(&lib, id, false, &a, &assets);
    assert_eq!(write_one(&plan, &file).unwrap().copied, 1);
    assert!(out.join(&assets).join("3fa2c1-cell.png").exists());
    let _ = fs::remove_dir_all(&base);
}

/// A Cancel during a big copy (a long recording) stops the export there,
/// not after the copy: no part of the file is left, nor anything made.
#[test]
fn a_stop_inside_a_big_copy_ends_the_export_there() {
    let base = scratch("stop-big");
    let a = app(&base);
    let big = vec![7u8; 3 << 20];
    fs::write(a.assets.join("3fa2c1-cell.png"), &big).unwrap();
    let mut lib = Library::new();
    let id = lib.create_note("Cells", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown("![](3fa2c1-cell.png)");
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let file = out.join("Cells.md");
    let assets = free_assets_name(&file);
    let plan = plan_of(&lib, id, false, &a, &assets);
    let part = out.join(&assets).join("3fa2c1-cell.png");
    // Asked while the copy is part-way: it's there, and not whole.
    let midway = std::cell::Cell::new(false);
    let go_on = || {
        if fs::metadata(&part).is_ok_and(|m| m.len() < big.len() as u64) {
            midway.set(true);
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        Ok(())
    };
    let r = write_one_with(&plan, &file, &Run { go_on: &go_on, summary: None, ..Run::default() });
    assert!(midway.get(), "asked part-way through the copy");
    assert_eq!(r.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert!(with_folders(&out).is_empty(), "{:?}", with_folders(&out));
    let _ = fs::remove_dir_all(&base);
}

/// "Exporting… N of M": told after each file and copy, one more each
/// time, a copy that fails counted too, ending at all of them; one note
/// likewise, its file last.
#[test]
fn the_progress_counts_each_file_and_copy_once() {
    let base = scratch("progress");
    let a = app(&base);
    let mut lib = Library::new();
    let root = lib.create_note("Biology", None).unwrap();
    let cells = lib.create_note("Cells", Some(root)).unwrap();
    lib.create_note("Genes", Some(root)).unwrap();
    let d = lib.get_mut(cells).unwrap();
    d.blocks = from_markdown("![](3fa2c1-cell.png)");
    d.blocks.push(learning_skills_core::Block::new(learning_skills_core::BlockId(7), BlockKind::Audio { src: a.audio.join("rec1.m4a").display().to_string(), duration_s: 12.0 }));
    let plan = plan_of(&lib, root, true, &a, ASSETS);
    assert_eq!((plan.files.len(), plan.copies.len(), steps(&plan)), (3, 2, 5));
    // The recording gone after the plan: its copy fails, and still counts.
    fs::remove_file(a.audio.join("rec1.m4a")).unwrap();
    let told = std::cell::RefCell::new(Vec::new());
    let progress = |done, of| told.borrow_mut().push((done, of));
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let done = write_tree_with(&plan, &out, &Run { progress: &progress, ..Run::default() }).unwrap();
    assert_eq!(done.not_copied.len(), 1);
    assert_eq!(*told.borrow(), (1..=5).map(|n| (n, 5)).collect::<Vec<_>>());

    told.borrow_mut().clear();
    let file = out.join("Cells.md");
    let plan = plan_of(&lib, cells, false, &a, &free_assets_name(&file));
    write_one_with(&plan, &file, &Run { progress: &progress, ..Run::default() }).unwrap();
    // Its picture (the recording's gone, so not planned), then its file.
    assert_eq!(*told.borrow(), vec![(1, 2), (2, 2)]);
    let _ = fs::remove_dir_all(&base);
}

// ---- For the PDF export (export-pdf.md, step 4) ----

/// A picture for a page is read by the copies' own rules: only a checked
/// file in the app's folders, opened without following a link, a regular
/// file, within its kind's size. A link in `assets/` leading out is never
/// read, by the check or by the open.
#[test]
fn a_picture_for_a_page_is_read_only_from_the_apps_own_folders() {
    let base = scratch("read-source");
    let app = app(&base);
    let pic = BlockKind::Image { src: "3fa2c1-cell.png".into(), alt: None, width: None };
    let src = source_for(&pic, &app.assets, &app.audio).expect("checked");
    assert_eq!(read_source(Path::new(&src.from)).unwrap(), b"cell picture");
    let out = BlockKind::Image { src: "link-out.png".into(), alt: None, width: None };
    assert!(source_for(&out, &app.assets, &app.audio).is_none(), "a link leading out isn't a source");
    let e = read_source(&app.assets.join("link-out.png")).expect_err("a link is never opened");
    assert!(!format!("{e}").contains("SECRET"));
    assert!(read_source(&app.assets).is_err(), "a folder isn't a file");
    let big = app.assets.join("big.png");
    fs::write(&big, vec![0u8; (learning_skills_store::assets::MAX_BYTES + 1) as usize]).unwrap();
    assert!(read_source(&big).is_err(), "past its kind's size");
    let _ = fs::remove_dir_all(&base);
}

fn pdf_plan() -> Plan {
    Plan {
        folder: "Trip".into(),
        files: vec![
            export::File { path: "Trip.pdf".into(), text: String::new() },
            export::File { path: "Days/Days.pdf".into(), text: String::new() },
            export::File { path: "Days/Monday.pdf".into(), text: String::new() },
        ],
        ..Plan::default()
    }
}

/// With `content`, each file gets the caller's bytes (a PDF) in place of
/// its text, in the same folders, by the same rules.
#[test]
fn a_tree_export_can_write_the_callers_bytes() {
    let base = scratch("content-tree");
    let content = |i: usize| -> io::Result<Vec<u8>> { Ok(format!("%PDF {i}").into_bytes()) };
    let done = write_tree_with(&pdf_plan(), &base, &Run { content: Some(&content), ..Run::default() }).unwrap();
    assert_eq!(done.files, 3);
    assert_eq!(fs::read(base.join("Trip/Trip.pdf")).unwrap(), b"%PDF 0");
    assert_eq!(fs::read(base.join("Trip/Days/Monday.pdf")).unwrap(), b"%PDF 2");
    let _ = fs::remove_dir_all(&base);
}

/// A file whose bytes can't be had stops the export, and what it made is
/// taken back: the picked folder is as it was.
#[test]
fn a_tree_export_whose_bytes_fail_leaves_nothing() {
    let base = scratch("content-fails");
    let content = |i: usize| -> io::Result<Vec<u8>> { if i == 2 { Err(io::Error::other("no page")) } else { Ok(b"%PDF".to_vec()) } };
    assert!(write_tree_with(&pdf_plan(), &base, &Run { content: Some(&content), ..Run::default() }).is_err());
    assert!(listing(&base).is_empty(), "{:?}", listing(&base));
    let _ = fs::remove_dir_all(&base);
}

/// One note: the bytes go to the dialog's file, by a temp file renamed.
#[test]
fn one_note_can_be_the_callers_bytes() {
    let base = scratch("content-one");
    let file = base.join("Trip.pdf");
    fs::write(&file, b"the old one").unwrap();
    let plan = Plan { files: vec![export::File { path: "Trip.pdf".into(), text: String::new() }], ..Plan::default() };
    let content = |_| -> io::Result<Vec<u8>> { Ok(b"%PDF new".to_vec()) };
    write_one_with(&plan, &file, &Run { content: Some(&content), ..Run::default() }).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"%PDF new");
    let failing = |_| -> io::Result<Vec<u8>> { Err(io::Error::other("no page")) };
    assert!(write_one_with(&plan, &file, &Run { content: Some(&failing), ..Run::default() }).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"%PDF new", "his file as it was");
    assert_eq!(listing(&base), ["Trip.pdf"], "no temp file left");
    let _ = fs::remove_dir_all(&base);
}
