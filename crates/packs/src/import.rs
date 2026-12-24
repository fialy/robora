//! A pack imported as a copy: new notes made by `Library::create_note`,
//! new random block ids, links pointing at the copies and nowhere else.
//! Everything is checked before anything is written.

use crate::rewrite::{Mapped, fresh_ids, map_texts, retain, rewrite_text};
use crate::{Origin, Pack, PackError, licence_name, long_date};
use learning_skills_core::links::NoteLink;
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The copy of the pack's root note.
    pub root: DocId,
    /// Every new note, in the pack's order.
    pub notes: Vec<DocId>,
    /// Each picture's name in the assets folder.
    pub pictures: Vec<String>,
}

fn is_web(src: &str) -> bool {
    let s = src.to_ascii_lowercase();
    s.starts_with("https://") || s.starts_with("http://")
}

/// Where a pack's picture goes in `assets`: its pack name, unless a
/// different file already has that name (then its full hash). `None` if
/// both names are taken by other files.
fn picture_name(assets: &Path, file: &str, sha256: &str) -> Result<(String, bool), PackError> {
    let ext = file.rsplit_once('.').map_or("", |(_, e)| e);
    for name in [file.to_string(), format!("{sha256}.{ext}")] {
        let path = learning_skills_store::assets::path_in(assets, &name).ok_or_else(|| PackError::Invalid(format!("not a picture name: {name:?}")))?;
        match std::fs::read(&path) {
            Ok(have) if learning_skills_store::assets::sha256_hex(&have) == sha256 => return Ok((name, false)),
            Ok(_) => continue,
            Err(_) if path.exists() => continue,
            Err(_) => return Ok((name, true)),
        }
    }
    Err(PackError::Io(format!("the assets folder already has other files named after {file}")))
}

/// The attribution kept in the copy (CC's title, author, source, licence).
fn attribution(pack: &Pack, downloaded_at: i64, origin: Option<&Origin>) -> Block {
    let m = &pack.manifest.meta;
    let by = if m.author.trim().is_empty() { String::new() } else { format!(" by {}", m.author.trim()) };
    let version = origin.map(|o| format!(", version {}", o.version)).unwrap_or_default();
    let mut b = Block::new(BlockId(0), BlockKind::Text);
    b.text = RichText::plain(format!(
        "From \u{201C}{}\u{201D}{by}{version}. Licence: {}. Downloaded {downloaded}.",
        m.title.trim(),
        licence_name(&m.licence),
        downloaded = long_date(downloaded_at)
    ));
    b
}

/// `pack` copied into `lib`, under `under` (the top level if `None`), its
/// pictures into `assets`. `downloaded_at` is when (Unix seconds); the
/// attribution says its date as `long_date` does; `origin`, the server's id and version when it was
/// downloaded (`None` for a pack from a file). The caller saves the
/// library.
///
/// Checked first, and nothing written if any check fails: the pack
/// (`Pack::check`: the tree, the limits, every picture but the SVGs'
/// contents, which `Pack::from_zip` had the reader check; the hash), and
/// `under`. Then the pictures are written and the notes made, in the
/// pack's order, each by `Library::create_note`.
pub fn import(lib: &mut Library, pack: &Pack, under: Option<DocId>, assets: &Path, downloaded_at: i64, origin: Option<&Origin>) -> Result<Imported, PackError> {
    import_in(lib, pack, under, assets, downloaded_at, origin, &|f, bytes| std::io::Write::write_all(f, bytes))
}

/// What this import made in the pictures folder, each by its exact path,
/// so that a failure removes those and nothing else: never by a pattern
/// or a prefix, never a file that was there before.
#[derive(Default)]
struct Made {
    files: Vec<std::path::PathBuf>,
    /// The folder, if this import made it.
    folder: Option<std::path::PathBuf>,
}

impl Made {
    fn undo(self) {
        for f in self.files.iter().rev() {
            let _ = std::fs::remove_file(f);
        }
        if let Some(d) = self.folder {
            // Only if empty: `remove_dir` never takes what's in it.
            let _ = std::fs::remove_dir(d);
        }
    }
}

/// Each picture whole under a temporary name in `assets`, then linked to
/// its name, which fails if anything is there by then (so nothing is
/// written through, and nothing that came meanwhile is replaced); the
/// temporary name goes once linked.
fn write_pictures(assets: &Path, to_write: &[(String, &Vec<u8>)], write: WriteAll, made: &mut Made) -> Result<(), PackError> {
    if to_write.is_empty() {
        return Ok(());
    }
    if !assets.is_dir() {
        std::fs::create_dir_all(assets).map_err(|e| PackError::Io(format!("the pictures' folder couldn't be made: {e}")))?;
        made.folder = Some(assets.to_path_buf());
    }
    let saved = |e: std::io::Error| PackError::Io(format!("a picture couldn't be saved: {e}"));
    for (name, bytes) in to_write {
        let path = assets.join(name);
        let temp = assets.join(format!(".{name}.partial-{}", unique()));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(saved)?;
        made.files.push(temp.clone());
        write(&mut f, bytes).map_err(saved)?;
        f.sync_all().map_err(saved)?;
        drop(f);
        std::fs::hard_link(&temp, &path).map_err(saved)?;
        made.files.push(path);
        std::fs::remove_file(&temp).map_err(saved)?;
        made.files.retain(|p| p != &temp);
    }
    Ok(())
}

/// A name no other write shares: this process, a count, the time.
fn unique() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{n}-{t}", std::process::id())
}

/// How a picture's bytes go into its file: `write_all`, or in a test a
/// disk that fills.
type WriteAll<'a> = &'a dyn Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>;

fn import_in(lib: &mut Library, pack: &Pack, under: Option<DocId>, assets: &Path, downloaded_at: i64, origin: Option<&Origin>, write: WriteAll) -> Result<Imported, PackError> {
    pack.check()?;
    if under.is_some_and(|u| lib.get(u).is_none()) {
        return Err(PackError::NoSuchNote);
    }
    let m = &pack.manifest;

    // Each picture's name in the assets folder.
    let mut names: HashMap<String, String> = HashMap::new();
    let mut to_write = Vec::new();
    for (p, bytes) in m.pictures.iter().zip(&pack.pictures) {
        let (name, new) = picture_name(assets, &p.file, &p.sha256)?;
        if new {
            to_write.push((name.clone(), bytes));
        }
        names.insert(format!("pictures/{}", p.file), name);
    }

    // Each note's blocks, read and cleaned before any note is made: only
    // the kinds a pack carries, pictures only from the pack or the web.
    let mut bodies: Vec<Vec<Block>> = Vec::with_capacity(pack.notes.len());
    for md in &pack.notes {
        let mut blocks = learning_skills_core::format::markdown::from_markdown(md);
        retain(&mut blocks, &mut |b| match &mut b.kind {
            BlockKind::Audio { .. } | BlockKind::Columns | BlockKind::File { .. } => false,
            BlockKind::Image { src, .. } => {
                if is_web(src) {
                    return true;
                }
                match names.get(src.as_str()) {
                    Some(n) => {
                        *src = n.clone();
                        true
                    }
                    None => false,
                }
            }
            _ => true,
        });
        bodies.push(blocks);
    }

    // Written from here on: all of them, or none.
    let mut made = Made::default();
    if let Err(e) = write_pictures(assets, &to_write, write, &mut made) {
        made.undo();
        return Err(e);
    }

    // The notes, each made the one way notes are made.
    let mut slug_of: HashMap<String, String> = HashMap::new();
    let mut ids: Vec<DocId> = Vec::with_capacity(m.notes.len());
    for n in &m.notes {
        let parent = match &n.parent {
            None => under,
            Some(p) => Some(ids[m.notes.iter().position(|e| &e.key == p).ok_or(PackError::NoSuchNote)?]),
        };
        let title = if n.title.trim().is_empty() { "Untitled" } else { n.title.trim() };
        let id = lib.create_note(title, parent).ok_or(PackError::NoSuchNote)?;
        slug_of.insert(n.key.clone(), lib.slug(id).unwrap_or_default().to_string());
        ids.push(id);
    }

    // Links: a pack key becomes its copy's slug. Anything else (a slug or
    // a title, written by whoever made the pack) is plain text, so a link
    // never lands in the downloader's own notes.
    let mark = |l: &NoteLink, _shown: &str| Mapped {
        link: slug_of.get(&l.note).map(|s| NoteLink { note: s.clone(), ..l.clone() }),
        text: None,
    };
    let plain = |_l: &NoteLink, alias: Option<&str>, inner: &str| Mapped {
        link: None,
        text: Some(alias.map(str::to_string).unwrap_or_else(|| inner.split('|').next().unwrap_or(inner).trim().to_string())),
    };
    for (i, (id, mut blocks)) in ids.iter().copied().zip(bodies).enumerate() {
        map_texts(&mut blocks, &|t: &RichText| rewrite_text(t, &mark, &plain));
        if i == 0 {
            blocks.push(attribution(pack, downloaded_at, origin));
        }
        fresh_ids(&mut blocks);
        if let Some(d) = lib.get_mut(id) {
            d.blocks = blocks;
        }
    }
    let pictures = m.pictures.iter().filter_map(|p| names.get(&format!("pictures/{}", p.file)).cloned()).collect();
    Ok(Imported { root: ids[0], notes: ids, pictures })
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
