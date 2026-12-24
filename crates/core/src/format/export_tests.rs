//! Export's plan (export-markdown.md), on made-up libraries only.

use super::*;
use crate::format::markdown::{from_markdown, to_markdown};
use crate::{Block, BlockId, Document, RichText};

/// A made-up library, built note by note.
struct Lib {
    lib: Library,
    locked: Vec<DocId>,
}

impl Lib {
    fn new() -> Lib {
        Lib { lib: Library::new(), locked: Vec::new() }
    }

    fn note(&mut self, title: &str, parent: Option<DocId>, md: &str) -> DocId {
        let id = self.lib.create_note(title, parent).unwrap();
        self.lib.get_mut(id).unwrap().blocks = from_markdown(md);
        id
    }

    fn slug(&self, id: DocId) -> String {
        self.lib.slug(id).unwrap().to_string()
    }

    fn lock(&mut self, id: DocId) {
        self.locked.push(id);
    }

    fn ask(&self, root: DocId, with_children: bool, links: Links) -> Plan {
        self.ask_with(root, with_children, links, false).expect("exported")
    }

    fn ask_with(&self, root: DocId, with_children: bool, links: Links, include_locked: bool) -> Result<Plan, Refused> {
        let locked = |id| self.locked.contains(&id);
        let uid = |id: DocId| Some(format!("uid-{}", id.0));
        plan(&Ask { lib: &self.lib, root, with_children, links, include_locked, locked: &locked, uid: &uid, source: &assets_only, assets: ASSETS })
    }
}

/// The caller's check, made up: a bare name is in `assets/`, a path under
/// `/app/audio/` is a recording; anything else isn't copied.
fn assets_only(kind: &BlockKind) -> Option<Source> {
    let src = match kind {
        BlockKind::Image { src, .. } => src,
        BlockKind::Audio { src, .. } => src,
        BlockKind::File { path, .. } => path,
        _ => return None,
    };
    if !src.contains('/') {
        return Some(Source { from: format!("/app/assets/{src}"), name: src.clone() });
    }
    src.strip_prefix("/app/audio/").map(|n| Source { from: src.clone(), name: n.to_string() })
}

fn paths(p: &Plan) -> Vec<&str> {
    p.files.iter().map(|f| f.path.as_str()).collect()
}

fn text_of<'a>(p: &'a Plan, path: &str) -> &'a str {
    &p.files.iter().find(|f| f.path == path).unwrap_or_else(|| panic!("no {path} in {:?}", paths(p))).text
}

/// The file's Markdown after its front matter.
fn body(text: &str) -> &str {
    let rest = text.strip_prefix("---\n").expect("front matter first");
    let end = rest.find("\n---\n").expect("its end");
    &rest[end + 5..]
}

/// Everything an export writes, as one string: names and text.
fn everything(p: &Plan) -> String {
    let mut s = p.folder.clone();
    for f in &p.files {
        s.push('\n');
        s.push_str(&f.path);
        s.push('\n');
        s.push_str(&f.text);
    }
    for c in &p.copies {
        s.push('\n');
        s.push_str(&c.to);
    }
    s
}

// ---- File names (§2) ----

#[test]
fn a_title_becomes_a_name_every_drive_takes() {
    for (title, want) in [
        ("Cells", "Cells"),
        ("a/b\\c:d", "a-b-c-d"),
        // The title as the app shows it: its Markdown stripped.
        ("Why? *Really* <now> | \"so\"", "Why- Really -now- - -so-"),
        ("tab\there", "tab-here"),
        ("  .hidden", "hidden"),
        ("trailing...  ", "trailing"),
        ("", "Untitled"),
        ("   ", "Untitled"),
        ("...", "Untitled"),
        ("CON", "CON_"),
        ("con", "con_"),
        ("CON .", "CON_"),
        ("nul.txt", "nul.txt_"),
        ("COM1", "COM1_"),
        ("Console", "Console"),
        ("🧬 DNA 🧪", "🧬 DNA 🧪"),
        // A wiki link's `#`, `^`, `[` and `]`, in both link styles.
        ("C# notes", "C- notes"),
        ("[Draft] plan ^v2", "-Draft- plan -v2"),
    ] {
        assert_eq!(file_name(title), want, "{title:?}");
    }
}

#[test]
fn a_long_title_is_cut_at_a_character_and_trimmed_again() {
    let long = "é".repeat(200);
    let n = file_name(&long);
    assert!(n.len() <= 120, "{}", n.len());
    assert!(long.starts_with(&n) && !n.is_empty());
    // A cut that lands on a space or a dot leaves neither at the end.
    let at_space = format!("{} tail", "a".repeat(119));
    assert_eq!(file_name(&at_space), "a".repeat(119));
    let at_dot = format!("{}. tail", "b".repeat(118));
    assert_eq!(file_name(&at_dot), "b".repeat(118));
}

#[test]
fn one_name_typed_two_ways_is_one_name() {
    let nfd = "Cafe\u{301}";
    assert_eq!(file_name(nfd), "Caf\u{e9}");
    assert_eq!(file_name(nfd), file_name("Caf\u{e9}"));
}

#[test]
fn siblings_a_drive_takes_for_one_name_get_numbers_that_are_free() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    for t in ["Cells", "cells", "Cells 2", "CELLS", "Straße", "STRASSE"] {
        l.note(t, Some(root), "");
    }
    let p = l.ask(root, true, Links::Wiki);
    assert_eq!(p.folder, "Biology");
    assert_eq!(paths(&p), ["Biology.md", "Cells.md", "cells 3.md", "Cells 2.md", "CELLS 4.md", "Straße.md", "STRASSE 2.md"]);
}

#[test]
fn a_note_titled_assets_never_takes_the_shared_folder() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    let a = l.note("assets", Some(root), "");
    l.note("inside", Some(a), "");
    l.note("Assets", Some(root), "");
    let p = l.ask(root, true, Links::Wiki);
    assert_eq!(paths(&p), ["Biology.md", "assets 2/assets 2.md", "assets 2/inside.md", "Assets 3.md"]);
}

// ---- The layout (§1) ----

#[test]
fn a_note_with_children_is_a_folder_holding_its_own_file() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "Life.");
    l.note("Cells", Some(root), "Small.");
    let g = l.note("Genetics", Some(root), "Genes.");
    l.note("DNA", Some(g), "Helix.");
    let p = l.ask(root, true, Links::Wiki);
    assert_eq!(p.folder, "Biology");
    assert_eq!(paths(&p), ["Biology.md", "Cells.md", "Genetics/Genetics.md", "Genetics/DNA.md"]);
    // One note alone: its file only, even with children.
    let one = l.ask(root, false, Links::Wiki);
    assert_eq!((one.folder.as_str(), paths(&one)), ("", vec!["Biology.md"]));
}

#[test]
fn each_file_has_its_front_matter_and_then_the_note_as_written() {
    let mut l = Lib::new();
    let md = "Some **bold** text. ^a1b2c3\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n> [!NOTE]\n> Careful.";
    let id = l.note("Biology", None, md);
    {
        let d = l.lib.get_mut(id).unwrap();
        d.created_at = 1_700_000_000;
        d.modified_at = 1_700_086_400;
    }
    let p = l.ask(id, false, Links::Standard);
    let t = text_of(&p, "Biology.md");
    let slug = l.slug(id);
    assert!(
        t.starts_with(&format!("---\nuid: \"uid-{}\"\nslug: \"{slug}\"\ncreated: 2023-11-14T22:13:20Z\nupdated: 2023-11-15T22:13:20Z\n---\n", id.0)),
        "{t}"
    );
    // A note without links or files: exactly what `to_markdown` writes.
    assert_eq!(body(t), to_markdown(l.lib.get(id).unwrap()));
}

#[test]
fn columns_are_written_one_after_another_and_nothing_is_dropped() {
    let mut l = Lib::new();
    let id = l.note("Biology", None, "");
    let col = |s: &str| {
        let mut c = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Text);
        c.children = vec![{
            let mut b = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Text);
            b.text = RichText::plain(s);
            b
        }];
        c
    };
    let mut cols = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Columns);
    cols.children = vec![col("Left side."), col("Right side.")];
    let mut callout = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Callout);
    callout.text = RichText::plain("Heads up.");
    callout.children = vec![{
        let mut b = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Text);
        b.text = RichText::plain("Inside the callout.");
        b
    }];
    l.lib.get_mut(id).unwrap().blocks = vec![cols, callout];
    let t = body(text_of(&l.ask(id, false, Links::Wiki), "Biology.md")).to_string();
    for s in ["Left side.", "Right side.", "Heads up.", "Inside the callout."] {
        assert!(t.contains(s), "{s} lost: {t}");
    }
    assert!(!t.contains("omitted"), "{t}");
    assert!(t.find("Left side.") < t.find("Right side."), "{t}");
}

// ---- Links (§3) ----

/// Biology ▸ Cells, Genetics ▸ DNA; and Chemistry outside the export.
fn linked() -> (Lib, DocId, [DocId; 4]) {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    let cells = l.note("Cells", Some(root), "Cells are small. ^c3lls\n\n## Membranes\n\nThin.");
    let g = l.note("Genetics", Some(root), "");
    let dna = l.note("DNA", Some(g), "");
    let chem = l.note("Chemistry", None, "Atoms.");
    let (sc, sh) = (l.slug(cells), l.slug(chem));
    l.lib.get_mut(dna).unwrap().blocks = from_markdown(&format!(
        "See [[{sc}|the cells]], [[{sc}#^c3lls|this line]], [[{sc}#Membranes|membranes]], [[#^here|above]], and [[{sh}|Chemistry]]."
    ));
    (l, root, [cells, g, dna, chem])
}

#[test]
fn wiki_links_point_at_paths_from_the_exports_root() {
    let (l, root, _) = linked();
    let t = body(text_of(&l.ask(root, true, Links::Wiki), "Genetics/DNA.md")).to_string();
    assert!(t.contains("[[Cells|the cells]]"), "{t}");
    assert!(t.contains("[[Cells#^c3lls|this line]]"), "{t}");
    assert!(t.contains("[[Cells#Membranes|membranes]]"), "{t}");
    assert!(t.contains("[[#^here|above]]"), "within the note, as it was: {t}");
    // Outside the export: the shown text, no link.
    assert!(t.contains("and Chemistry."), "{t}");
    assert!(!t.contains(&l.slug(l.lib.roots()[1])), "no slug of a note outside: {t}");
}

#[test]
fn standard_links_are_relative_to_the_linking_file() {
    let (l, root, [cells, ..]) = linked();
    let p = l.ask(root, true, Links::Standard);
    let t = body(text_of(&p, "Genetics/DNA.md")).to_string();
    assert!(t.contains("[the cells](../Cells.md)"), "{t}");
    assert!(t.contains("[this line](../Cells.md#^c3lls)"), "{t}");
    assert!(t.contains("[membranes](../Cells.md#Membranes)"), "{t}");
    assert!(t.contains("and Chemistry."), "{t}");
    assert!(!t.contains(&l.slug(cells)), "no slugs left: {t}");
    // The anchor stays on its block, for the link to land on.
    assert!(body(text_of(&p, "Cells.md")).contains("Cells are small. ^c3lls"));
}

#[test]
fn a_path_with_spaces_is_written_so_it_stays_one_link() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    let cm = l.note("Cell membranes", Some(root), "");
    let s = l.slug(cm);
    let other = l.note("Notes", Some(root), &format!("[[{s}|membranes]]"));
    let p = l.ask(root, true, Links::Standard);
    let _ = other;
    assert!(body(text_of(&p, "Notes.md")).contains("[membranes](<Cell membranes.md>)"), "{p:?}");
}

#[test]
fn a_heading_with_spaces_and_a_title_with_a_hash_stay_one_link() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    let c = l.note("C# notes", Some(root), "## Membrane walls\n\nThin.");
    let s = l.slug(c);
    l.note("Notes", Some(root), &format!("[[{s}#Membrane walls|walls]] and [[{s}|the C notes]]"));
    let std = l.ask(root, true, Links::Standard);
    let t = body(text_of(&std, "Notes.md")).to_string();
    assert!(t.contains("[walls](<C- notes.md#Membrane walls>)"), "{t}");
    let wiki = l.ask(root, true, Links::Wiki);
    let t = body(text_of(&wiki, "Notes.md")).to_string();
    assert!(t.contains("[[C- notes#Membrane walls|walls]]") && t.contains("[[C- notes|the C notes]]"), "{t}");
}

#[test]
fn a_copys_name_is_one_name_whatever_the_caller_passes() {
    let mut l = Lib::new();
    let id = l.note("Biology", None, "![](a.png)\n\n![](b.png)\n\n![](data:image/png;base64,AAAA)");
    let odd = |kind: &BlockKind| match kind {
        BlockKind::Image { src, .. } if src == "a.png" => Some(Source { from: "/app/assets/a.png".into(), name: "../../x.png".into() }),
        BlockKind::Image { src, .. } if src == "b.png" => Some(Source { from: "/app/assets/b.png".into(), name: ".hidden.png".into() }),
        _ => None,
    };
    let locked = |_| false;
    let uid = |_| None;
    let p = plan(&Ask { lib: &l.lib, root: id, with_children: false, links: Links::Wiki, include_locked: false, locked: &locked, uid: &uid, source: &odd, assets: ASSETS }).unwrap();
    for c in &p.copies {
        let name = c.to.strip_prefix("assets/").expect("in assets/");
        assert!(!name.contains('/') && !name.contains('\\') && !name.starts_with('.'), "{c:?}");
    }
    assert_eq!(p.copies.len(), 2);
    // An inline picture stays as it is, and isn't listed.
    assert!(text_of(&p, "Biology.md").contains("data:image/png;base64,AAAA") && p.not_copied.is_empty(), "{p:?}");
}

// ---- Locked notes (§6) ----

/// Biology with a locked "Secret plans" (a heading, a picture and an
/// unlocked child), and links to it of every kind; a locked note outside
/// the export too.
fn with_locked() -> (Lib, DocId, DocId) {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "");
    let secret = l.note("Secret plans", Some(root), "## Hidden heading\n\nThe vault code.\n\n![](secret-pic.png)");
    l.note("Under the secret", Some(secret), "Child text.\n\n![](child-pic.png)");
    let away = l.note("Far secret", None, "Far text.");
    l.lock(secret);
    l.lock(away);
    let (s, a) = (l.slug(secret), l.slug(away));
    l.note(
        "Links",
        Some(root),
        &format!("[[{s}|Secret plans]] · [[{s}]] · [[{s}#Hidden heading|Hidden heading]] · [[{s}|my own words]] · [[{a}|Far secret]]\n\n![](shared-pic.png)"),
    );
    (l, root, secret)
}

#[test]
fn nothing_of_a_locked_note_is_written_by_default() {
    let (l, root, secret) = with_locked();
    for links in [Links::Wiki, Links::Standard] {
        let p = l.ask(root, true, links);
        let all = everything(&p);
        for leak in ["Secret plans", "Hidden heading", "vault code", "secret-pic", "Under the secret", "Child text", "child-pic", "Far secret", "Far text"] {
            assert!(!all.contains(leak), "{leak} written ({links:?}): {all}");
        }
        for id in [secret, l.lib.roots()[1]] {
            assert!(!all.contains(&l.slug(id)), "a locked slug written ({links:?}): {all}");
        }
        assert_eq!(paths(&p), ["Biology.md", "Links.md"], "{links:?}");
        assert_eq!((p.locked_left_out, p.under_locked_left_out), (1, 1));
        let t = body(text_of(&p, "Links.md")).to_string();
        // Its title, its slug, its heading, and a locked note outside the
        // export (the locked rule first): each "a locked note".
        assert_eq!(t.matches(LOCKED_LINK).count(), 4, "{t}");
        // His own words for it stay, with no link.
        assert!(t.contains("my own words"), "{t}");
        assert!(!t.contains("[my own words]") && !t.contains("|my own words"), "{t}");
        // Only the written notes' pictures.
        assert_eq!(p.copies, [Copy { from: "/app/assets/shared-pic.png".into(), to: "assets/shared-pic.png".into() }]);
    }
}

#[test]
fn a_locked_note_itself_is_refused_unless_the_box_is_ticked() {
    let (l, _, secret) = with_locked();
    assert_eq!(l.ask_with(secret, true, Links::Wiki, false), Err(Refused::Locked));
    assert_eq!(l.ask_with(secret, false, Links::Wiki, false), Err(Refused::Locked));
    let p = l.ask_with(secret, true, Links::Wiki, true).unwrap();
    assert_eq!(paths(&p), ["Secret plans.md", "Under the secret.md"]);
    assert_eq!(p.folder, "Secret plans");
}

#[test]
fn with_the_box_ticked_locked_notes_and_their_children_come_too() {
    let (l, root, _) = with_locked();
    let p = l.ask_with(root, true, Links::Wiki, true).unwrap();
    assert_eq!(paths(&p), ["Biology.md", "Secret plans/Secret plans.md", "Secret plans/Under the secret.md", "Links.md"]);
    assert_eq!((p.locked_left_out, p.under_locked_left_out), (0, 0));
    assert!(body(text_of(&p, "Links.md")).contains("[[Secret plans/Secret plans|Secret plans]]"));
}

#[test]
fn a_lock_list_that_cant_be_read_exports_nothing() {
    let (l, root, _) = with_locked();
    let all = |_| true;
    let uid = |_| None;
    let r = plan(&Ask { lib: &l.lib, root, with_children: true, links: Links::Wiki, include_locked: false, locked: &all, uid: &uid, source: &assets_only, assets: ASSETS });
    assert_eq!(r, Err(Refused::Locked));
}

// ---- Files beside the notes (§4) ----

#[test]
fn only_files_the_caller_allows_are_copied_and_no_other_path_is_written() {
    let mut l = Lib::new();
    let id = l.note(
        "Biology",
        None,
        "![a cell](3fa2c1-cell.png)\n\n![drawing](a91e.svg)\n\n![](/Users/someone/.ssh/id_ed25519.png)\n\n![web](https://example.org/x.png)",
    );
    {
        let d = l.lib.get_mut(id).unwrap();
        let mut audio = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Audio { src: "/app/audio/rec1.m4a".into(), duration_s: 12.0 });
        audio.text = RichText::plain("");
        let elsewhere = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Audio { src: "/tmp/other/rec2.m4a".into(), duration_s: 3.0 });
        let file = Block::new(BlockId(crate::block::random_block_id()), BlockKind::File { path: "/etc/passwd".into(), name: "passwords".into() });
        d.blocks.extend([audio, elsewhere, file]);
    }
    let g = l.note("Genetics", Some(id), "");
    l.note("DNA", Some(g), "![a cell](3fa2c1-cell.png)");
    let p = l.ask(id, true, Links::Wiki);
    assert_eq!(
        p.copies,
        [
            Copy { from: "/app/assets/3fa2c1-cell.png".into(), to: "assets/3fa2c1-cell.png".into() },
            Copy { from: "/app/assets/a91e.svg".into(), to: "assets/a91e.svg".into() },
            Copy { from: "/app/audio/rec1.m4a".into(), to: "assets/rec1.m4a".into() },
        ],
        "once each, only what the caller allows"
    );
    let t = body(text_of(&p, "Biology.md")).to_string();
    assert!(t.contains("![a cell](assets/3fa2c1-cell.png)"), "{t}");
    assert!(t.contains("](assets/a91e.svg)"), "{t}");
    assert!(t.contains("![[assets/rec1.m4a]]"), "the recording, played in Obsidian: {t}");
    let std = body(text_of(&l.ask(id, true, Links::Standard), "Biology.md")).to_string();
    assert!(std.contains("[Recording (12 s)](assets/rec1.m4a)") && !std.contains("![Recording"), "a plain link: {std}");
    assert!(t.contains("https://example.org/x.png"), "web pictures stay: {t}");
    for gone in ["/Users/someone", "/tmp/other", "/etc/passwd", "/app/"] {
        assert!(!all_text(&p).contains(gone), "{gone} written: {t}");
    }
    assert!(t.contains("id_ed25519.png (not exported)") && t.contains("rec2.m4a (not exported)") && t.contains("passwd (not exported)"), "{t}");
    assert_eq!(p.not_copied, ["/Users/someone/.ssh/id_ed25519.png", "/tmp/other/rec2.m4a", "/etc/passwd"]);
    // The nested note's picture: one folder up.
    assert!(body(text_of(&p, "Genetics/DNA.md")).contains("](../assets/3fa2c1-cell.png)"), "{p:?}");
}

fn all_text(p: &Plan) -> String {
    p.files.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_note_that_isnt_there_is_refused() {
    let l = Lib::new();
    let none = |_| false;
    let uid = |_| None;
    let r = plan(&Ask { lib: &l.lib, root: DocId(999), with_children: false, links: Links::Wiki, include_locked: false, locked: &none, uid: &uid, source: &assets_only, assets: ASSETS });
    assert_eq!(r, Err(Refused::NoNote));
    let _ = Document::default();
}

#[test]
fn the_callers_assets_folder_is_one_clean_name() {
    let mut l = Lib::new();
    let id = l.note("Biology", None, "![](a.png)");
    let locked = |_| false;
    let uid = |_| None;
    for (asked, want) in [("Biology assets", "Biology assets"), ("../x", "-x"), (".hidden", "hidden"), ("a/b", "a-b")] {
        let p = plan(&Ask { lib: &l.lib, root: id, with_children: false, links: Links::Standard, include_locked: false, locked: &locked, uid: &uid, source: &assets_only, assets: asked }).unwrap();
        assert_eq!(p.copies[0].to, format!("{want}/a.png"), "{asked}");
        assert!(text_of(&p, "Biology.md").contains(&format!("](<{want}/a.png>)")) || text_of(&p, "Biology.md").contains(&format!("]({want}/a.png)")), "{asked}: {p:?}");
    }
}

/// The summary file: when, the links, the counts, the tree with titles,
/// and nothing of a locked note but its count, and no path.
#[test]
fn the_summary_file_has_the_counts_and_the_tree_and_no_locked_titles() {
    let mut l = Lib::new();
    let root = l.note("Biology", None, "Top.");
    let cells = l.note("Cells", Some(root), "![](3fa2c1-cell.png)\n\n![](/Users/someone/Desktop/far.png)");
    let secret = l.note("Secret plans", Some(root), "The vault code.");
    l.note("Under the secret", Some(secret), "More.");
    let g = l.note("Genetics", Some(root), "");
    let s = l.slug(secret);
    l.note("DNA", Some(g), &format!("See [[{s}]] and [[nowhere at all]]."));
    l.lock(secret);
    let _ = cells;
    let p = l.ask(root, true, Links::Standard);
    let text = summary_text(&p, Links::Standard, 1_766_448_000, &["assets/broken.png".to_string()]);
    assert!(text.starts_with("Exported 2025-12-23 00:00:00 UTC, with standard Markdown links."), "{text}");
    for line in ["4 notes", "1 picture, 0 recordings, 0 other files", "2 links to notes not in this export", "1 note locked from the AI left out, with 1 note under them", "Not copied, as they're outside the app's own folders: far.png", "Couldn\u{2019}t be copied: broken.png"] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(text.ends_with("The notes, in the order of the tree:\nBiology\n  Cells\n  Genetics\n    DNA\n"), "{text}");
    for leak in ["Secret", "vault", "Under the", "/Users", "Desktop"] {
        assert!(!text.contains(leak), "{leak}: {text}");
    }
}

// ---- PDF (export-pdf.md, step 4): the plan's notes as documents ----

/// The PDF's note, by its path: the rewritten document.
fn doc_of<'a>(p: &'a Plan, path: &str) -> &'a Document {
    let i = p.files.iter().position(|f| f.path == path).unwrap_or_else(|| panic!("no {path} in {:?}", paths(p)));
    &p.docs[i]
}

/// Every link in a document's text, with the words it's on.
fn links_in(d: &Document) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(b: &Block, out: &mut Vec<(String, String)>) {
        for (r, m) in b.text.spans() {
            if let Some(u) = &m.link {
                out.push((b.text.text[r].to_string(), u.clone()));
            }
        }
        b.children.iter().for_each(|c| walk(c, out));
    }
    d.blocks.iter().for_each(|b| walk(b, &mut out));
    out
}

#[test]
fn a_pdf_export_names_its_files_pdf_and_keeps_the_notes_as_documents() {
    let (l, root, _) = linked();
    let p = l.ask(root, true, Links::Pdf);
    assert_eq!(paths(&p), ["Biology.pdf", "Cells.pdf", "Genetics/Genetics.pdf", "Genetics/DNA.pdf"]);
    assert_eq!(p.docs.len(), p.files.len(), "one document per file");
    assert!(p.files.iter().all(|f| f.text.is_empty()), "no Markdown made");
    assert_eq!(doc_of(&p, "Cells.pdf").title.text, "Cells");
    // Markdown is as it was: no documents kept.
    assert!(l.ask(root, true, Links::Standard).docs.is_empty());
}

#[test]
fn a_pdf_note_link_points_at_the_other_pdf_with_its_anchor() {
    let (l, root, [cells, ..]) = linked();
    let p = l.ask(root, true, Links::Pdf);
    let found = links_in(doc_of(&p, "Genetics/DNA.pdf"));
    let link = |words: &str| {
        let u = &found.iter().find(|(w, _)| w == words).unwrap_or_else(|| panic!("{words}: {found:?}")).1;
        crate::links::NoteLink::from_url(u).unwrap_or_else(|| panic!("{words}: still a note link: {u}"))
    };
    let to = |note: &str, heading: Option<&str>, anchor: Option<&str>| crate::links::NoteLink {
        note: note.into(),
        heading: heading.map(Into::into),
        anchor: anchor.map(Into::into),
    };
    assert_eq!(link("the cells"), to("../Cells.pdf", None, None));
    assert_eq!(link("this line"), to("../Cells.pdf", None, Some("c3lls")));
    assert_eq!(link("membranes"), to("../Cells.pdf", Some("Membranes"), None));
    assert_eq!(link("above"), to("", None, Some("here")), "within the note, as it was");
    assert!(found.iter().all(|(w, _)| w != "Chemistry"), "outside the export: words alone: {found:?}");
    assert!(found.iter().all(|(_, u)| !u.contains(&l.slug(cells))), "no slugs: {found:?}");
}

#[test]
fn a_pdf_link_to_a_locked_note_is_its_words_or_a_locked_note() {
    let (l, root, _) = with_locked();
    let p = l.ask(root, true, Links::Pdf);
    assert_eq!(paths(&p), ["Biology.pdf", "Links.pdf"]);
    let d = doc_of(&p, "Links.pdf");
    assert!(links_in(d).is_empty(), "no link to a locked note: {:?}", links_in(d));
    let text: String = d.blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n");
    assert!(!text.contains("Secret plans") && !text.contains("Hidden heading") && !text.contains("Far secret"), "{text}");
    assert!(text.contains(LOCKED_LINK) && text.contains("my own words"), "{text}");
}

#[test]
fn a_pdf_picture_keeps_its_checked_source_and_nothing_is_copied() {
    let mut l = Lib::new();
    let root = l.note("Trip", None, "![a lake](lake.png)\n\n![](https://example.com/web.png)");
    let blocks = &mut l.lib.get_mut(root).unwrap().blocks;
    blocks.push(Block::new(BlockId(899), BlockKind::Image { src: "/etc/passwd".into(), alt: None, width: None }));
    let mut rec = Block::new(BlockId(900), BlockKind::Audio { src: "/app/audio/talk.m4a".into(), duration_s: 12.0 });
    rec.children.push(Block { text: RichText::plain("What she said about the lake."), ..Block::new(BlockId(901), BlockKind::Text) });
    blocks.push(rec);
    blocks.push(Block::new(BlockId(902), BlockKind::Audio { src: "/app/audio/odd.m4a".into(), duration_s: f32::NAN }));
    let p = l.ask(root, false, Links::Pdf);
    assert!(p.copies.is_empty(), "nothing copied: {:?}", p.copies);
    let d = doc_of(&p, "Trip.pdf");
    let kinds: Vec<&BlockKind> = d.blocks.iter().map(|b| &b.kind).collect();
    assert!(matches!(kinds[0], BlockKind::Image { src, alt, .. } if src == "/app/assets/lake.png" && alt.as_deref() == Some("a lake")), "{kinds:?}");
    assert!(matches!(kinds[1], BlockKind::Image { src, .. } if src == "https://example.com/web.png"), "a web picture as it was");
    assert!(d.blocks[2].text.text.contains("passwd (not exported)"), "refused: {:?}", d.blocks[2]);
    assert_eq!(p.not_copied, ["/etc/passwd"]);
    let rec = &d.blocks[3];
    assert!(matches!(rec.kind, BlockKind::Text) && rec.text.text.contains("Recording (12 s)"), "{rec:?}");
    assert!(links_in(d).is_empty(), "a recording is words only: {:?}", links_in(d));
    assert_eq!(d.blocks[4].text.text, "What she said about the lake.", "what's under it follows it");
    assert_eq!(d.blocks[5].text.text, "Recording", "no length when it isn't a number");
}

/// What's written under a recording (notes, a transcript) or a picture is
/// exported after it, whether it's copied or left out: an export never
/// drops words without saying so.
#[test]
fn words_under_a_recording_are_exported() {
    let mut l = Lib::new();
    let id = l.note("Interview", None, "");
    let under = |id: u64, words: &str| Block { text: RichText::plain(words), ..Block::new(BlockId(id), BlockKind::Text) };
    let mut kept = Block::new(BlockId(10), BlockKind::Audio { src: "/app/audio/talk.m4a".into(), duration_s: 12.0 });
    kept.children.push(under(11, "What she said about the lake."));
    let mut refused = Block::new(BlockId(20), BlockKind::Audio { src: "/tmp/other/old.m4a".into(), duration_s: 3.0 });
    refused.children.push(under(21, "The older talk, by the river."));
    let mut pic = Block::new(BlockId(30), BlockKind::Image { src: "lake.png".into(), alt: None, width: None });
    pic.children.push(under(31, "Taken from the north shore."));
    // One level down: a recording inside a quote.
    let mut deep = Block::new(BlockId(40), BlockKind::Audio { src: "/app/audio/deep.m4a".into(), duration_s: 5.0 });
    deep.children.push(under(41, "Said in the quoted talk."));
    let mut quote = Block::new(BlockId(42), BlockKind::Quote);
    quote.children.push(deep);
    l.lib.get_mut(id).unwrap().blocks = vec![kept, refused, pic, quote];
    for links in [Links::Wiki, Links::Standard] {
        let p = l.ask(id, false, links);
        let t = body(text_of(&p, "Interview.md")).to_string();
        assert!(t.contains("What she said about the lake."), "{links:?}, under a copied recording: {t}");
        assert!(t.contains("The older talk, by the river."), "{links:?}, under one not exported: {t}");
        assert!(t.contains("old.m4a (not exported)"), "{t}");
        assert!(t.contains("Taken from the north shore."), "{links:?}, under a picture: {t}");
        assert!(t.find("lake.png") < t.find("Taken from"), "after it: {t}");
        assert!(t.contains("> Said in the quoted talk."), "{links:?}, inside the quote: {t}");
    }
}
