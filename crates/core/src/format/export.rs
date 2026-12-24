//! Export as Markdown (docs/design/export-markdown.md): a note, or a note
//! and the notes under it, planned as files and the copies beside them.
//!
//! Pure: nothing here reads or writes a file. The caller passes what only
//! it knows (each note's uid, the AI lock, and which of a block's files may
//! be copied) and writes the plan out itself.

use crate::{BlockKind, DocId, Library};

/// How links between exported notes are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Links {
    /// `[[Genetics/DNA|shown]]`: the path from the export's root, for
    /// Obsidian with the export's folder as its vault.
    Wiki,
    /// `[shown](Genetics/DNA.md)`, relative to the linking note's file.
    Standard,
    /// For a PDF export (export-pdf.md): files named `.pdf`, and each note
    /// kept as a document (`Plan::docs`), not Markdown. A note link in the
    /// export stays a note link whose `note` is the other PDF's path from
    /// this one (`../Cells.pdf`), with its heading or anchor. A picture
    /// keeps its checked source (`Source::from`) for the caller to read;
    /// nothing is copied, and a recording or file is its words alone.
    Pdf,
}

/// A block's file the caller has checked may be copied: inside the app's
/// own `assets/` or `audio/`, by its canonical path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Where the writer reads it from (the caller's own key: a canonical
    /// path).
    pub from: String,
    /// The file's name in the export's `assets/`.
    pub name: String,
}

/// What to export, and what only the caller knows.
pub struct Ask<'a> {
    pub lib: &'a Library,
    pub root: DocId,
    /// The notes under `root` too ("Export with Notes Under It…").
    pub with_children: bool,
    pub links: Links,
    /// "Include notes locked from the AI": off by default.
    pub include_locked: bool,
    /// Locked from the AI. A lock list that can't be read: every note.
    pub locked: &'a dyn Fn(DocId) -> bool,
    /// The note's sync uid, for its front matter.
    pub uid: &'a dyn Fn(DocId) -> Option<String>,
    /// A picture's, recording's or file's source, if it may be copied.
    pub source: &'a dyn Fn(&BlockKind) -> Option<Source>,
    /// The folder copies go in: `assets`, or for one note beside a taken
    /// `assets/`, the free name the writer found (`<title> assets`).
    pub assets: &'a str,
}

/// One Markdown file: its path inside the export, `/`-separated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub text: String,
}

/// One copy into the export's `assets/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub from: String,
    /// `assets/<name>`.
    pub to: String,
}

/// Everything an export writes, and what the summary says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// The folder a tree export is made in (named after the root note);
    /// empty for one note, which goes where the save dialog said.
    pub folder: String,
    /// In the tree's order.
    pub files: Vec<File>,
    pub copies: Vec<Copy>,
    /// Notes locked from the AI that were left out, and the notes under
    /// them: counts only, never titles.
    pub locked_left_out: usize,
    pub under_locked_left_out: usize,
    /// Sources not copied (as the note had them), for the summary on
    /// screen only. The files say "(not exported)" and the name alone.
    pub not_copied: Vec<String>,
    /// Copies by kind, for the summary.
    pub pictures: usize,
    pub recordings: usize,
    pub other_files: usize,
    /// Links to notes not in the export (or left out), written as their
    /// words alone.
    pub links_made_plain: usize,
    /// The notes exported, in the tree's order: how deep under the root,
    /// and the title as shown.
    pub tree: Vec<(usize, String)>,
    /// With `Links::Pdf`, each file's note as rewritten, in `files`' order
    /// (whose `text` is then empty); else empty.
    pub docs: Vec<crate::Document>,
}

/// Why nothing is exported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The note itself is locked from the AI, and the box isn't ticked.
    Locked,
    /// The note isn't there.
    NoNote,
}

/// What a locked note's link shows when its shown text came from it.
pub const LOCKED_LINK: &str = "a locked note";

/// A file or folder name from a note's title (export-markdown.md §2), in
/// this order: characters a drive refuses (and `# ^ [ ]`, which end or
/// split a wiki link) replaced, NFC, ends trimmed,
/// cut to `MAX_NAME` bytes, trimmed again, "Untitled" if empty, then
/// Windows' reserved names.
pub fn file_name(title: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let replaced: String = crate::links::shown_title(title)
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']') { '-' } else { c })
        .collect();
    let nfc: String = replaced.nfc().collect();
    let mut name = trim_ends(&nfc).to_string();
    if name.len() > MAX_NAME {
        let mut end = MAX_NAME;
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        name = trim_ends(&name).to_string();
    }
    if name.is_empty() {
        name = "Untitled".into();
    }
    if is_reserved(&name) {
        name.push('_');
    }
    name
}

/// A name's longest, in UTF-8 bytes: room for ` 99`, `.md` and more under
/// the 255-byte limit.
const MAX_NAME: usize = 120;

/// Leading dots and spaces, and trailing ones (Windows drops those).
fn trim_ends(s: &str) -> &str {
    s.trim_matches(|c: char| c == '.' || c.is_whitespace())
}

/// `CON`, `NUL`, `COM1`… with or without an extension.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0')
}

/// One name as a drive compares it: Unicode case folding, in NFC.
fn folded(name: &str) -> unicase::UniCase<String> {
    unicase::UniCase::unicode(name.to_string())
}

/// Siblings' names: each keeps its own if it's free, in the tree's order;
/// the ones that clash then get the first free ` 2`, ` 3`…  `taken`
/// holds what's already used in the folder (and `assets` at the root).
fn names_for(titles: &[String], taken: &mut Vec<unicase::UniCase<String>>) -> Vec<String> {
    let base: Vec<String> = titles.iter().map(|t| file_name(t)).collect();
    let mut out: Vec<Option<String>> = vec![None; base.len()];
    for (i, b) in base.iter().enumerate() {
        let f = folded(b);
        if !taken.contains(&f) {
            taken.push(f);
            out[i] = Some(b.clone());
        }
    }
    for (i, b) in base.iter().enumerate() {
        if out[i].is_some() {
            continue;
        }
        let mut n = 2;
        let name = loop {
            let candidate = format!("{b} {n}");
            if !taken.contains(&folded(&candidate)) {
                break candidate;
            }
            n += 1;
        };
        taken.push(folded(&name));
        out[i] = Some(name);
    }
    out.into_iter().map(Option::unwrap_or_default).collect()
}

/// Where each exported note's file is.
struct Placed {
    /// Path of its `.md`, `/`-separated, inside the export.
    path: String,
}

/// The export, planned.
pub fn plan(ask: &Ask) -> Result<Plan, Refused> {
    let lib = ask.lib;
    let root_doc = lib.get(ask.root).ok_or(Refused::NoNote)?;
    let left_out = |id: DocId| !ask.include_locked && (ask.locked)(id);
    if left_out(ask.root) {
        return Err(Refused::Locked);
    }
    // The caller's folder name, made one clean name like any other.
    let assets = file_name(ask.assets);
    let ask = &Ask { assets: &assets, ..*ask };
    let mut plan = Plan::default();
    let mut placed: std::collections::HashMap<DocId, Placed> = std::collections::HashMap::new();
    let mut order: Vec<DocId> = Vec::new();
    let root_name = file_name(&root_doc.title.text);
    if ask.with_children {
        plan.folder = root_name.clone();
        // The root's own file, then its children beside it; `assets` is
        // the shared folder's.
        let mut taken = vec![folded(&root_name), folded(ask.assets)];
        placed.insert(ask.root, Placed { path: format!("{root_name}.{}", ext(ask)) });
        order.push(ask.root);
        place_children(ask, ask.root, "", &mut taken, &mut placed, &mut order, &mut plan);
    } else {
        placed.insert(ask.root, Placed { path: format!("{root_name}.{}", ext(ask)) });
        order.push(ask.root);
    }
    // `[[Title]]` links found from one walk, not one each (same answers).
    let titles = crate::links::TitleIndex::new(lib);
    let mut copied: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut asset_names: Vec<unicase::UniCase<String>> = Vec::new();
    for id in order {
        let Some(doc) = lib.get(id) else { continue };
        let path = placed[&id].path.clone();
        let depth = path.matches('/').count();
        let up = "../".repeat(depth);
        let mut doc = doc.clone();
        let mut blocks = flatten(std::mem::take(&mut doc.blocks));
        for b in &mut blocks {
            rewrite_block(b, ask, &titles, &path, &placed, &up, &mut plan, &mut copied, &mut asset_names);
        }
        doc.blocks = blocks;
        if ask.links == Links::Pdf {
            plan.files.push(File { path, text: String::new() });
            plan.docs.push(doc);
            continue;
        }
        let text = format!("{}{}", front_matter(ask, id, &doc), crate::format::markdown::to_markdown(&doc));
        plan.files.push(File { path, text });
    }
    // The tree as it is, only the notes exported.
    let mut stack = vec![(ask.root, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if !placed.contains_key(&id) {
            continue;
        }
        let title = lib.get(id).map(|d| crate::links::shown_title(&d.title.text)).unwrap_or_default();
        plan.tree.push((depth, if title.trim().is_empty() { "Untitled".into() } else { title }));
        if ask.with_children {
            stack.extend(lib.children(id).iter().rev().map(|&c| (c, depth + 1)));
        }
    }
    Ok(plan)
}

/// The name of the summary a tree export has at its root.
pub const SUMMARY_FILE: &str = "Export summary.txt";

/// `SUMMARY_FILE`'s text: when, which links, the counts, and the notes in
/// the tree's order. Locked notes left out only as counts; copies not
/// made by their names alone, never a path: those outside the app's
/// folders (the plan's) and those that failed as they were written
/// (`failed`, the writer's).
pub fn summary_text(plan: &Plan, links: Links, now: i64, failed: &[String]) -> String {
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let mut out = format!("Exported {} UTC, with {}.\n\n", utc(now).replace('T', " ").trim_end_matches('Z'), match links {
        Links::Wiki => "Obsidian links",
        Links::Standard => "standard Markdown links",
        Links::Pdf => "PDF files",
    });
    out.push_str(&format!("{}\n", n(plan.files.len(), "note", "notes")));
    out.push_str(&format!("{}, {}, {}\n", n(plan.pictures, "picture", "pictures"), n(plan.recordings, "recording", "recordings"), n(plan.other_files, "other file", "other files")));
    if plan.links_made_plain > 0 {
        out.push_str(&format!("{} to notes not in this export, written as their words alone\n", n(plan.links_made_plain, "link", "links")));
    }
    if plan.locked_left_out > 0 {
        out.push_str(&format!("{} locked from the AI left out, with {} under them\n", n(plan.locked_left_out, "note", "notes"), n(plan.under_locked_left_out, "note", "notes")));
    }
    if !plan.not_copied.is_empty() {
        let names: Vec<&str> = plan.not_copied.iter().map(|s| s.rsplit(['/', '\\']).next().unwrap_or("")).collect();
        out.push_str(&format!("Not copied, as they're outside the app's own folders: {}\n", names.join(", ")));
    }
    if !failed.is_empty() {
        let names: Vec<&str> = failed.iter().map(|s| s.rsplit(['/', '\\']).next().unwrap_or("")).collect();
        out.push_str(&format!("Couldn\u{2019}t be copied: {}\n", names.join(", ")));
    }
    out.push_str("\nThe notes, in the order of the tree:\n");
    for (depth, title) in &plan.tree {
        out.push_str(&format!("{}{title}\n", "  ".repeat(*depth)));
    }
    out
}

/// A note's file's extension: `pdf` for a PDF export, else `md`.
fn ext(ask: &Ask) -> &'static str {
    if ask.links == Links::Pdf { "pdf" } else { "md" }
}

/// The shared folder of pictures, drawings and recordings, unless the
/// writer had to find another (`Ask::assets`).
pub const ASSETS: &str = "assets";

/// `parent`'s children, in the tree's order, into `folder` (`""`: the
/// export's root). A child with children is a folder holding its own file.
fn place_children(
    ask: &Ask,
    parent: DocId,
    folder: &str,
    taken: &mut Vec<unicase::UniCase<String>>,
    placed: &mut std::collections::HashMap<DocId, Placed>,
    order: &mut Vec<DocId>,
    plan: &mut Plan,
) {
    let lib = ask.lib;
    let mut kept = Vec::new();
    for &c in lib.children(parent) {
        if !lib.contains(c) {
            continue;
        }
        if !ask.include_locked && (ask.locked)(c) {
            plan.locked_left_out += 1;
            plan.under_locked_left_out += descendants(lib, c);
            continue;
        }
        kept.push(c);
    }
    let titles: Vec<String> = kept.iter().map(|&c| lib.get(c).map(|d| d.title.text.clone()).unwrap_or_default()).collect();
    let names = names_for(&titles, taken);
    for (&c, name) in kept.iter().zip(names) {
        let has_children = lib.children(c).iter().any(|&g| lib.contains(g));
        if has_children {
            let dir = format!("{folder}{name}/");
            placed.insert(c, Placed { path: format!("{dir}{name}.{}", ext(ask)) });
            order.push(c);
            let mut inner = vec![folded(&name)];
            place_children(ask, c, &dir, &mut inner, placed, order, plan);
        } else {
            placed.insert(c, Placed { path: format!("{folder}{name}.{}", ext(ask)) });
            order.push(c);
        }
    }
}

fn descendants(lib: &Library, id: DocId) -> usize {
    lib.children(id).iter().filter(|&&c| lib.contains(c)).map(|&c| 1 + descendants(lib, c)).sum()
}

/// Columns written one after another (a divider between them), and a
/// callout's children after it in a quote: nothing he wrote is dropped.
fn flatten(blocks: Vec<crate::Block>) -> Vec<crate::Block> {
    use crate::{Block, BlockId, BlockKind};
    let mut out = Vec::new();
    for mut b in blocks {
        match b.kind {
            BlockKind::Columns => {
                let cols = std::mem::take(&mut b.children);
                for (i, mut col) in cols.into_iter().enumerate() {
                    if i > 0 {
                        out.push(Block::new(BlockId(crate::block::random_block_id()), BlockKind::Divider));
                    }
                    let inner = std::mem::take(&mut col.children);
                    if !col.text.text.is_empty() || inner.is_empty() {
                        out.push(col);
                    }
                    out.extend(flatten(inner));
                }
            }
            BlockKind::Callout if !b.children.is_empty() => {
                let inner = flatten(std::mem::take(&mut b.children));
                out.push(b);
                let mut quote = Block::new(BlockId(crate::block::random_block_id()), BlockKind::Quote);
                quote.children = inner;
                out.push(quote);
            }
            // A picture, recording or file is written as one line, which
            // Markdown can't nest anything under: what's written under it
            // (notes, a transcript) follows it instead, never dropped.
            BlockKind::Image { .. } | BlockKind::Audio { .. } | BlockKind::File { .. } if !b.children.is_empty() => {
                let inner = flatten(std::mem::take(&mut b.children));
                out.push(b);
                out.extend(inner);
            }
            _ => {
                b.children = flatten(std::mem::take(&mut b.children));
                out.push(b);
            }
        }
    }
    out
}

/// A block's links and files, for the export.
#[allow(clippy::too_many_arguments)]
fn rewrite_block(
    b: &mut crate::Block,
    ask: &Ask,
    titles: &crate::links::TitleIndex,
    path: &str,
    placed: &std::collections::HashMap<DocId, Placed>,
    up: &str,
    plan: &mut Plan,
    copied: &mut std::collections::HashMap<String, String>,
    asset_names: &mut Vec<unicase::UniCase<String>>,
) {
    use crate::{BlockKind, RichText};
    b.text = rewrite_links(&b.text, ask, titles, path, placed, &mut plan.links_made_plain);
    if let BlockKind::Table(t) = &mut b.kind {
        for row in &mut t.rows {
            for cell in row {
                cell.text = rewrite_links(&cell.text, ask, titles, path, placed, &mut plan.links_made_plain);
            }
        }
    }
    let src = match &b.kind {
        BlockKind::Image { src, .. } => Some(src.clone()),
        BlockKind::Audio { src, .. } if !src.is_empty() => Some(src.clone()),
        BlockKind::File { path, .. } => Some(path.clone()),
        _ => None,
    };
    if let Some(src) = src {
        if matches!(b.kind, BlockKind::Image { .. }) && (src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:")) {
            // A web picture stays its URL, and an inline one as it is;
            // nothing is fetched.
        } else if let (Some(source), Links::Pdf) = ((ask.source)(&b.kind), ask.links) {
            // Nothing copied: a picture keeps its checked source for the
            // caller to read; a recording or file is its words.
            b.kind = match std::mem::replace(&mut b.kind, BlockKind::Divider) {
                BlockKind::Image { alt, width, .. } => BlockKind::Image { src: source.from, alt, width },
                BlockKind::Audio { duration_s, .. } => {
                    // Its name and length; what's written under it stays.
                    let name = b.clip_name().filter(|n| !n.is_empty()).unwrap_or("Recording").to_string();
                    let words = if duration_s.is_finite() && duration_s >= 0.0 { format!("{name} ({duration_s:.0} s)") } else { name };
                    b.text = RichText::plain(words);
                    BlockKind::Text
                }
                BlockKind::File { name: shown, .. } => {
                    b.text = RichText::plain(shown);
                    BlockKind::Text
                }
                other => other,
            };
        } else if let Some(source) = (ask.source)(&b.kind) {
            let name = match copied.get(&source.from) {
                Some(n) => n.clone(),
                None => {
                    let n = asset_name(&source.name, asset_names);
                    copied.insert(source.from.clone(), n.clone());
                    plan.copies.push(Copy { from: source.from.clone(), to: format!("{}/{n}", ask.assets) });
                    match b.kind {
                        BlockKind::Image { .. } => plan.pictures += 1,
                        BlockKind::Audio { .. } => plan.recordings += 1,
                        _ => plan.other_files += 1,
                    }
                    n
                }
            };
            let at = format!("{up}{}/{name}", ask.assets);
            b.kind = match std::mem::replace(&mut b.kind, BlockKind::Divider) {
                BlockKind::Image { alt, width, .. } => BlockKind::Image { src: at, alt, width },
                BlockKind::Audio { duration_s, .. } => {
                    let shown = b.clip_name().map(str::to_string).filter(|n| !n.is_empty());
                    let words = match shown {
                        Some(n) => format!("{n} ({:.0} s)", duration_s),
                        None => format!("Recording ({:.0} s)", duration_s),
                    };
                    b.text = file_line(ask.links, &at, &words);
                    b.children.clear();
                    BlockKind::Text
                }
                BlockKind::File { name: shown, .. } => {
                    b.text = file_line(ask.links, &at, &shown);
                    BlockKind::Text
                }
                other => other,
            };
        } else {
            plan.not_copied.push(src.clone());
            let name = src.rsplit('/').next().unwrap_or("").to_string();
            b.kind = BlockKind::Text;
            b.text = RichText::plain(format!("{name} (not exported)"));
            b.children.clear();
        }
    }
    for c in &mut b.children {
        rewrite_block(c, ask, titles, path, placed, up, plan, copied, asset_names);
    }
}

/// A recording's or file's line: `![[path]]` with wiki links (Obsidian
/// plays a recording in place), else a plain link to it.
fn file_line(links: Links, at: &str, words: &str) -> crate::RichText {
    use crate::{Marks, RichText};
    let mut t = RichText::default();
    match links {
        Links::Wiki => {
            t.push("!", Marks::default());
            t.push(at, Marks { link: Some(crate::links::NoteLink::note(at).url()), ..Marks::default() });
        }
        Links::Standard | Links::Pdf => t.push(words, Marks { link: Some(at.to_string()), ..Marks::default() }),
    }
    t
}

/// A free name in the assets folder for a copy: one path component,
/// whatever the caller's `Source::name` (its stem made a file name, its
/// extension kept only if it's short letters and digits).
fn asset_name(name: &str, taken: &mut Vec<unicase::UniCase<String>>) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !e.is_empty() && e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()) => (s, Some(e.to_ascii_lowercase())),
        _ => (name, None),
    };
    let stem = file_name(stem);
    let base = match ext {
        Some(e) => format!("{stem}.{e}"),
        None => stem,
    };
    let mut candidate = base.clone();
    let mut n = 2;
    while taken.contains(&folded(&candidate)) {
        candidate = match base.rsplit_once('.') {
            Some((stem, ext)) => format!("{stem} {n}.{ext}"),
            None => format!("{base} {n}"),
        };
        n += 1;
    }
    taken.push(folded(&candidate));
    candidate
}

/// Each note link in `text`, for the export: to an exported note, its
/// path; to a locked note left out, "a locked note" unless its shown text
/// is an alias he typed (the locked rule first); to any other note, its
/// shown text with no link.
fn rewrite_links(text: &crate::RichText, ask: &Ask, titles: &crate::links::TitleIndex, path: &str, placed: &std::collections::HashMap<DocId, Placed>, plain: &mut usize) -> crate::RichText {
    use crate::links::{self, NoteLink};
    use crate::{Marks, RichText};
    let spans: Vec<(std::ops::Range<usize>, Marks)> = text.spans().map(|(r, m)| (r, m.clone())).collect();
    if !spans.iter().any(|(_, m)| m.link.as_deref().is_some_and(|u| u.starts_with(links::PREFIX))) {
        return text.clone();
    }
    let mut out = RichText::default();
    let mut i = 0;
    while i < spans.len() {
        let url = spans[i].1.link.clone();
        let link = url.as_deref().and_then(NoteLink::from_url);
        let Some(link) = link else {
            out.push(&text.text[spans[i].0.clone()], spans[i].1.clone());
            i += 1;
            continue;
        };
        // One link: every run that carries the same URL.
        let mut j = i;
        while j < spans.len() && spans[j].1.link == url {
            j += 1;
        }
        let shown: String = spans[i..j].iter().map(|(r, _)| &text.text[r.clone()]).collect();
        if link.note.is_empty() {
            for (r, m) in &spans[i..j] {
                out.push(&text.text[r.clone()], m.clone());
            }
            i = j;
            continue;
        }
        let target = titles.resolve(ask.lib, &link.note);
        let locked = target.is_some_and(|t| !ask.include_locked && (ask.locked)(t));
        match (target, locked) {
            (Some(t), true) => {
                let doc = ask.lib.get(t);
                let title = doc.map(|d| links::shown_title(&d.title.text)).unwrap_or_default();
                let from_it = |s: &str| {
                    let s = s.trim().to_lowercase();
                    let has = |w: &str| !w.trim().is_empty() && s.contains(&w.trim().to_lowercase());
                    s.is_empty() || has(&title) || has(&link.note) || link.heading.as_deref().is_some_and(has) || ask.lib.slug(t).is_some_and(has)
                };
                let words = if from_it(&shown) { LOCKED_LINK.to_string() } else { shown.clone() };
                *plain += 1;
                out.push(&words, Marks { link: None, ..spans[i].1.clone() });
            }
            (Some(t), false) if placed.contains_key(&t) => {
                let to = &placed[&t].path;
                let new = match ask.links {
                    Links::Wiki => NoteLink { note: to.trim_end_matches(".md").to_string(), heading: link.heading.clone(), anchor: link.anchor.clone() }.url(),
                    Links::Pdf => NoteLink { note: relative(path, to), heading: link.heading.clone(), anchor: link.anchor.clone() }.url(),
                    Links::Standard => {
                        let mut u = relative(path, to);
                        match (&link.anchor, &link.heading) {
                            (Some(a), _) => u.push_str(&format!("#^{a}")),
                            (None, Some(h)) => u.push_str(&format!("#{h}")),
                            _ => {}
                        }
                        u
                    }
                };
                for (r, m) in &spans[i..j] {
                    out.push(&text.text[r.clone()], Marks { link: Some(new.clone()), ..m.clone() });
                }
            }
            _ => {
                // Outside the export (or not found): the shown text alone.
                *plain += 1;
                for (r, m) in &spans[i..j] {
                    out.push(&text.text[r.clone()], Marks { link: None, ..m.clone() });
                }
            }
        }
        i = j;
    }
    out
}

/// `to`'s path from `from`'s folder, both inside the export.
fn relative(from: &str, to: &str) -> String {
    let from_dirs: Vec<&str> = from.split('/').collect::<Vec<_>>().split_last().map(|(_, d)| d.to_vec()).unwrap_or_default();
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dirs.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); from_dirs.len() - common];
    parts.extend(to_parts[common..].iter().map(|s| s.to_string()));
    parts.join("/")
}

/// `---`, uid, slug, created and updated, `---`: nothing else.
fn front_matter(ask: &Ask, id: DocId, doc: &crate::Document) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut out = String::from("---\n");
    if let Some(uid) = (ask.uid)(id) {
        out.push_str(&format!("uid: {}\n", q(&uid)));
    }
    if let Some(slug) = ask.lib.slug(id) {
        out.push_str(&format!("slug: {}\n", q(slug)));
    }
    out.push_str(&format!("created: {}\n", utc(doc.created_at)));
    out.push_str(&format!("updated: {}\n", utc(doc.modified_at)));
    out.push_str("---\n");
    out
}

/// Unix seconds as ISO 8601 in UTC (`2023-11-14T22:13:20Z`).
fn utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
