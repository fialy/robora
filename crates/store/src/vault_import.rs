//! Bringing an old Obsidian vault's pictures and recordings into the
//! library (vault-attachments.md). The old import left his references as
//! text (`![[cat.png]]`, `[[voice.m4a]]`, `[a](b/c.m4a)` or a link mark);
//! this finds the files they name, in the vault, read in place and never
//! changed, and puts them in as blocks.
//!
//! - **Pictures** go into `assets/` (`assets::add`: checked, hashed name,
//!   the same bytes found again by SHA-256), and the reference becomes an
//!   Image block in place.
//! - **m4a** recordings go through `store_audio` (the app's own folder),
//!   and become Audio blocks. opus is the caller's choice (`Options`).
//! - **A canvas** isn't brought: its reference becomes plain text.
//! - **Other kinds** (PDF, video, text) wait for file sync: left as they
//!   are and counted.
//! - **Nothing dropped silently:** a reference that matches no file, or
//!   two, or can't be taken, is in `Report::not_brought` with its note.
//!
//! Run twice, the second run changes nothing: a converted reference is a
//! block, not text, and a picture already stored is found by its hash.

use crate::assets;
use learning_skills_core::block::random_block_id;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// Kinds that become File blocks (`files::add`, file-sync.md step 8): kept
/// in `assets/files/` and synced to the hub that takes files.
const FILES: &[&str] = &["pdf", "mp4", "mov", "txt", "lua"];
/// Kinds the library's files don't take (not on `files`' allow-list): left
/// as text, counted as waiting.
const WAITING: &[&str] = &["mp3", "wav"];

/// A canvas reference becomes this, after the canvas's name.
pub const CANVAS_TEXT: &str = "(Obsidian canvas, not imported)";

/// The vault's files (not its Markdown), found once.
pub struct Vault {
    root: PathBuf,
    /// Vault-relative, `/`-separated.
    files: Vec<String>,
    /// Which files a note in the vault names (by Obsidian's order): the
    /// same from run to run, whatever the library has converted since.
    named: Vec<bool>,
}

/// Which file a reference names, by Obsidian's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    One(usize),
    Ambiguous(usize),
    Missing,
}

impl Vault {
    /// The plain files under `root`, hidden folders and files skipped; a
    /// link is never followed (a file is only what's really in the vault).
    pub fn scan(root: &Path) -> std::io::Result<Vault> {
        let root = root.canonicalize()?;
        let mut files = Vec::new();
        let mut notes = Vec::new();
        let mut dirs = vec![root.clone()];
        while let Some(d) = dirs.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&d)?.filter_map(Result::ok).collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let name = e.file_name();
                let Some(name) = name.to_str() else { continue };
                if name.starts_with('.') {
                    continue;
                }
                let Ok(t) = e.file_type() else { continue };
                if t.is_dir() {
                    dirs.push(e.path());
                } else if t.is_file() && name.to_ascii_lowercase().ends_with(".md") {
                    notes.push(e.path());
                } else if t.is_file() {
                    let rel = e.path().strip_prefix(&root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    files.push(rel);
                }
            }
        }
        files.sort();
        let mut v = Vault { named: vec![false; files.len()], root, files };
        for n in notes {
            let Ok(text) = std::fs::read_to_string(&n) else { continue };
            for r in refs_in(&RichText::plain(text)) {
                if let Found::One(f) = v.resolve(&r.target) {
                    v.named[f] = true;
                }
            }
        }
        Ok(v)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// `target` as a note wrote it: an exact path from the vault's root,
    /// else the one file whose path ends in it, else the one file of that
    /// name. Any case; `%20` and the like decoded.
    pub fn resolve(&self, target: &str) -> Found {
        let t = percent_decode(target.trim()).replace('\\', "/");
        let t = t.trim_start_matches("./").to_lowercase();
        if t.is_empty() {
            return Found::Missing;
        }
        if let Some(i) = self.files.iter().position(|f| f.to_lowercase() == t) {
            return Found::One(i);
        }
        let end = format!("/{t}");
        let ends: Vec<usize> = (0..self.files.len()).filter(|&i| self.files[i].to_lowercase().ends_with(&end)).collect();
        match ends.len() {
            1 => return Found::One(ends[0]),
            n if n > 1 => return Found::Ambiguous(n),
            _ => {}
        }
        let name = t.rsplit('/').next().unwrap_or(&t);
        let named: Vec<usize> = (0..self.files.len()).filter(|&i| self.files[i].rsplit('/').next().is_some_and(|n| n.to_lowercase() == name)).collect();
        match named.len() {
            0 => Found::Missing,
            1 => Found::One(named[0]),
            n => Found::Ambiguous(n),
        }
    }

    /// File `i`'s path, only if it's still a plain file inside the vault
    /// (not a link out of it).
    fn path(&self, i: usize) -> Option<PathBuf> {
        let p = self.root.join(&self.files[i]);
        let meta = std::fs::symlink_metadata(&p).ok()?;
        if !meta.is_file() {
            return None;
        }
        p.canonicalize().ok().filter(|r| r.starts_with(&self.root))
    }

    fn name(&self, i: usize) -> &str {
        self.files[i].rsplit('/').next().unwrap_or(&self.files[i])
    }
}

/// opus recordings (his question 3): left waiting with the other files,
/// or through `store_audio` (which converts them) as Audio blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Opus {
    #[default]
    Wait,
    Audio,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub opus: Opus,
    /// His answer to question 2 ("bring them to the folder data"): the
    /// vault's files no reference names, canvases aside, copied unchanged
    /// into this folder with their names and subfolders, to browse in the
    /// Finder. Not assets: not in the table, not synced, no blocks.
    /// `None`: left in the vault.
    pub unnamed_to: Option<PathBuf>,
}

/// Why a reference wasn't brought over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Two or more files match it.
    Ambiguous(usize),
    /// No file of that name.
    Missing,
    /// The file is there but couldn't be taken (too big, not a picture,
    /// unreadable): the reason as the app words it.
    Refused(String),
}

/// One reference not brought over, for the "Couldn't bring over" list:
/// its note and what it named, shown only on his Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotBrought {
    /// `None`: a vault file for the "unnamed" note, not a reference.
    pub note: Option<DocId>,
    pub target: String,
    pub why: Why,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub pictures: usize,
    pub recordings: usize,
    pub canvases: usize,
    /// PDF, video, text and lua references made File blocks.
    pub files: usize,
    /// mp3 and wav references, and (by default) opus: left as they are.
    pub waiting: usize,
    pub not_brought: Vec<NotBrought>,
    /// Files no reference names, copied to `Options::unnamed_to` this run
    /// (one already there with the same bytes isn't copied again).
    pub unnamed_copied: usize,
    /// The notes changed.
    pub notes: Vec<DocId>,
}

/// A reference in a block's text: its byte range, what it names, and
/// whether it's a link mark (whose text stays) rather than written text.
#[derive(Debug, Clone, PartialEq)]
struct Ref {
    range: std::ops::Range<usize>,
    target: String,
    mark: bool,
}

fn ext(target: &str) -> String {
    let t = target.split(['#', '?']).next().unwrap_or(target);
    let name = t.rsplit('/').next().unwrap_or(t);
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn is_attachment(e: &str) -> bool {
    PICTURES.contains(&e) || FILES.contains(&e) || WAITING.contains(&e) || matches!(e, "m4a" | "opus" | "canvas")
}

fn is_url(t: &str) -> bool {
    let t = t.trim_start_matches('<');
    t.find(':').is_some_and(|i| i > 1 && t[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
}

/// The attachment references written in `text` (`![[…]]`, `[[…]]`,
/// `![…](…)`, `[…](…)`) and made by link marks, in order.
fn refs_in(text: &RichText) -> Vec<Ref> {
    let s = &text.text;
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let bang = rest.starts_with('!');
        let at = if bang { i + 1 } else { i };
        if s[at..].starts_with("[[")
            && let Some(close) = s[at + 2..].find("]]")
        {
            let inner = &s[at + 2..at + 2 + close];
            let target = inner.split('|').next().unwrap_or("").split('#').next().unwrap_or("").trim();
            let end = at + 2 + close + 2;
            if !inner.contains('\n') && is_attachment(&ext(target)) {
                out.push(Ref { range: i..end, target: target.to_string(), mark: false });
                i = end;
                continue;
            }
        }
        if s[at..].starts_with('[')
            && let Some(cb) = s[at + 1..].find("](")
            && !s[at + 1..at + 1 + cb].contains(['\n', '['])
        {
            let open = at + 1 + cb + 2;
            if let Some(cp) = s[open..].find(')') {
                let raw = s[open..open + cp].trim();
                let target = raw.trim_start_matches('<').trim_end_matches('>').split(" \"").next().unwrap_or("").trim();
                let end = open + cp + 1;
                if !raw.contains('\n') && !is_url(target) && is_attachment(&ext(target)) {
                    out.push(Ref { range: i..end, target: target.to_string(), mark: false });
                    i = end;
                    continue;
                }
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    for (range, marks) in text.spans() {
        if let Some(l) = &marks.link
            && !is_url(l)
            && is_attachment(&ext(l))
            && !out.iter().any(|r| r.range.start < range.end && range.start < r.range.end)
        {
            out.push(Ref { range, target: l.clone(), mark: true });
        }
    }
    out.sort_by_key(|r| r.range.start);
    out
}

/// Copies a recording into the app's own folder: its `src` and length
/// in seconds, or why not.
pub type StoreAudio<'a> = &'a mut dyn FnMut(&Path) -> Result<(String, f32), String>;

/// What one reference becomes.
enum Becomes {
    Block(BlockKind),
    Text(String),
    Stays,
}

/// The import, over every note in `lib`. `store_audio` copies a
/// recording into the app's folder: its `src` and length.
pub fn import(conn: &Connection, lib: &mut Library, vault: &Vault, opts: &Options, store_audio: StoreAudio<'_>) -> Report {
    let mut report = Report::default();
    let mut used = vec![false; vault.files.len()];
    // A file stored once this run: the same kind again (two references).
    let mut stored: HashMap<usize, Result<BlockKind, String>> = HashMap::new();
    let mut ids = Vec::new();
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(id) = stack.pop() {
        ids.push(id);
        stack.extend(lib.children(id).iter().copied());
    }
    ids.sort_by_key(|d| d.0);
    for id in ids {
        let Some(doc) = lib.get(id) else { continue };
        if !doc.blocks.iter().any(|b| !refs_in(&b.text).is_empty()) {
            continue;
        }
        let mut blocks = doc.blocks.clone();
        let mut changed = false;
        let mut i = 0;
        while i < blocks.len() {
            let refs = refs_in(&blocks[i].text);
            if refs.is_empty() || matches!(blocks[i].kind, BlockKind::Code { .. }) {
                i += 1;
                continue;
            }
            let mut after: Vec<BlockKind> = Vec::new();
            let mut text = blocks[i].text.clone();
            // From the end, so earlier ranges stay where they are.
            let mut edits: Vec<(Ref, Becomes)> = Vec::new();
            for r in refs {
                let e = ext(&r.target);
                let becomes = if e == "canvas" {
                    let name = r.target.rsplit('/').next().unwrap_or(&r.target).to_string();
                    report.canvases += 1;
                    Becomes::Text(if r.mark { format!(" {CANVAS_TEXT}") } else { format!("{name} {CANVAS_TEXT}") })
                } else if WAITING.contains(&e.as_str()) || (e == "opus" && opts.opus == Opus::Wait) {
                    if let Found::One(f) = vault.resolve(&r.target) {
                        used[f] = true;
                    }
                    report.waiting += 1;
                    Becomes::Stays
                } else {
                    match vault.resolve(&r.target) {
                        Found::One(f) => {
                            used[f] = true;
                            let kind = stored.entry(f).or_insert_with(|| take(conn, vault, f, &e, store_audio)).clone();
                            match kind {
                                Ok(k) => {
                                    match k {
                                        BlockKind::Image { .. } => report.pictures += 1,
                                        BlockKind::File { .. } => report.files += 1,
                                        _ => report.recordings += 1,
                                    }
                                    Becomes::Block(k)
                                }
                                Err(why) => {
                                    report.not_brought.push(NotBrought { note: Some(id), target: r.target.clone(), why: Why::Refused(why) });
                                    Becomes::Stays
                                }
                            }
                        }
                        Found::Ambiguous(n) => {
                            report.not_brought.push(NotBrought { note: Some(id), target: r.target.clone(), why: Why::Ambiguous(n) });
                            Becomes::Stays
                        }
                        Found::Missing => {
                            report.not_brought.push(NotBrought { note: Some(id), target: r.target.clone(), why: Why::Missing });
                            Becomes::Stays
                        }
                    }
                };
                edits.push((r, becomes));
            }
            for (r, becomes) in edits.iter().rev() {
                match becomes {
                    Becomes::Stays => {}
                    Becomes::Text(t) if r.mark => {
                        text.update_marks(r.range.clone(), |m| m.link = None);
                        text.insert_plain(r.range.end, t, Default::default());
                    }
                    Becomes::Text(t) => text.replace(r.range.clone(), &RichText::plain(t.as_str())),
                    Becomes::Block(_) if r.mark => text.update_marks(r.range.clone(), |m| m.link = None),
                    Becomes::Block(_) => text.delete(r.range.clone()),
                }
            }
            for (_, becomes) in edits {
                if let Becomes::Block(k) = becomes {
                    after.push(k);
                }
            }
            if text == blocks[i].text {
                i += 1;
                continue;
            }
            changed = true;
            let depth = blocks[i].depth;
            let mut new: Vec<Block> = after
                .into_iter()
                .map(|k| {
                    let mut b = Block::new(BlockId(random_block_id()), k);
                    b.depth = depth;
                    b
                })
                .collect();
            let only_refs = text.text.trim().is_empty() && matches!(blocks[i].kind, BlockKind::Text) && blocks[i].children.is_empty();
            if only_refs && !new.is_empty() {
                // The block was only its references: the first takes its
                // place, keeping its id.
                let first = new.remove(0);
                blocks[i].kind = first.kind;
                blocks[i].text = RichText::default();
            } else {
                // Whitespace left at the ends by a reference taken out.
                let t = text.text.clone();
                let (lead, trail) = (t.len() - t.trim_start().len(), t.len() - t.trim_end().len());
                if trail > 0 {
                    text.delete(t.len() - trail..t.len());
                }
                if lead > 0 && lead < t.len() {
                    text.delete(0..lead);
                }
                blocks[i].text = text;
            }
            let n = new.len();
            for (k, b) in new.into_iter().enumerate() {
                blocks.insert(i + 1 + k, b);
            }
            i += 1 + n;
        }
        if changed {
            if let Some(d) = lib.get_mut(id) {
                d.blocks = blocks;
            }
            report.notes.push(id);
        }
    }
    if let Some(to) = &opts.unnamed_to {
        for f in (0..vault.files.len()).filter(|&f| !used[f] && !vault.named[f] && ext(&vault.files[f]) != "canvas") {
            match copy_unnamed(vault, f, to) {
                Ok(true) => report.unnamed_copied += 1,
                Ok(false) => {}
                Err(why) => report.not_brought.push(NotBrought { note: None, target: vault.files[f].clone(), why: Why::Refused(why) }),
            }
        }
    }
    report
}

/// Vault file `f` copied to the same place under `to`. `false`: the
/// same bytes are there already. A different file at that place is never
/// overwritten, and a link there is never written through.
fn copy_unnamed(vault: &Vault, f: usize, to: &Path) -> Result<bool, String> {
    let from = vault.path(f).ok_or("not a plain file inside the vault")?;
    let rel = Path::new(&vault.files[f]);
    if rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err("not a plain path".into());
    }
    let dest = to.join(rel);
    // Each folder on the way, `to` itself included, checked before any is
    // made: one that's a link (which could lead anywhere) is refused, so
    // nothing is ever made through it.
    let mut at = to.to_path_buf();
    let folders = rel.parent().map(|p| p.components().collect::<Vec<_>>()).unwrap_or_default();
    for step in std::iter::once(None).chain(folders.into_iter().map(Some)) {
        if let Some(c) = step {
            at.push(c);
        }
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => return Err("a folder on the way is a link".into()),
            Ok(m) if !m.is_dir() => return Err("something other than a folder is on the way".into()),
            Ok(_) => {}
            Err(_) => std::fs::create_dir(&at).map_err(|e| e.to_string())?,
        }
    }
    match std::fs::symlink_metadata(&dest) {
        Ok(m) if m.is_file() => {
            let same = std::fs::read(&dest).ok() == std::fs::read(&from).ok();
            if same { Ok(false) } else { Err("a different file of that name is there".into()) }
        }
        Ok(_) => Err("something other than a file is there".into()),
        Err(_) => {
            std::fs::copy(&from, &dest).map_err(|e| e.to_string())?;
            Ok(true)
        }
    }
}

/// File `f` taken in: a picture into `assets/`, a recording through
/// `store_audio`. The block it becomes, or why not.
fn take(conn: &Connection, vault: &Vault, f: usize, e: &str, store_audio: StoreAudio<'_>) -> Result<BlockKind, String> {
    let path = vault.path(f).ok_or("not a plain file inside the vault")?;
    if PICTURES.contains(&e) {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let stem = vault.name(f).rsplit_once('.').map_or(vault.name(f), |(s, _)| s);
        let src = assets::add(conn, &bytes, e, Some(stem)).map_err(|e| e.to_string())?;
        Ok(BlockKind::Image { src, alt: None, width: None })
    } else if FILES.contains(&e) {
        // Over the limit: refused before it's read.
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if size > crate::files::MAX_BYTES as u64 {
            return Err("larger than 50 MB".into());
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let name = vault.name(f).to_string();
        let path = crate::files::add(conn, &bytes, &name)?;
        Ok(BlockKind::File { path, name })
    } else {
        let (src, duration_s) = store_audio(&path)?;
        Ok(BlockKind::Audio { src, duration_s })
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

#[cfg(test)]
#[path = "vault_import_tests.rs"]
mod tests;
