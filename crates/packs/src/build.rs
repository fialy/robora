//! A pack from a note and its subtree. Nothing is written anywhere: the
//! caller shows the pack (and what was left out) and decides.

use crate::rewrite::{Mapped, map_texts, retain, rewrite_text};
use crate::{FORMAT, Manifest, Meta, NoteEntry, Pack, PackError, PictureEntry, note_file, note_key, picture_file};
use learning_skills_core::links::{NoteLink, resolve, shown_title};
use learning_skills_core::{BlockKind, DocId, Document, Library, RichText};
use std::collections::HashMap;
use std::path::Path;

/// What one note lost on the way into the pack, for the preview.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeftOut {
    /// The note's key (`p3`).
    pub key: String,
    pub recordings: usize,
    pub columns: usize,
    pub files: usize,
    /// Pictures whose file isn't in the assets folder, or isn't a picture
    /// we take.
    pub missing_pictures: usize,
    /// Links to notes outside the pack: now plain text. Each: the title
    /// the link showed.
    pub links_out: Vec<String>,
    /// Pictures loaded from the web (they stay as their address).
    pub web_pictures: Vec<String>,
}

impl LeftOut {
    pub fn is_empty(&self) -> bool {
        self.recordings + self.columns + self.files + self.missing_pictures == 0 && self.links_out.is_empty() && self.web_pictures.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct Built {
    pub pack: Pack,
    /// One per note that lost something, in the pack's order.
    pub left_out: Vec<LeftOut>,
}

/// `root` and every note under it, in tree order (a note, then its
/// children, in order).
fn subtree(lib: &Library, root: DocId) -> Vec<DocId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(lib.children(id).iter().rev().copied());
    }
    out
}

/// A note's title as one plain line, within the limit.
fn title_line(doc: &Document) -> String {
    let t: String = doc.title.text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    t.trim().chars().take(crate::MAX_TITLE).collect()
}

fn is_web(src: &str) -> bool {
    let s = src.to_ascii_lowercase();
    s.starts_with("https://") || s.starts_with("http://")
}

/// The pack of `root` and its subtree: each note's body as Markdown, its
/// links to notes in the pack as `[[pN]]`, links out as plain text, its
/// pictures from `assets` named by their hash. Recordings, columns and
/// attached files are left out (they're counted in `left_out`).
pub fn build(lib: &Library, root: DocId, assets: &Path, meta: Meta) -> Result<Built, PackError> {
    if lib.get(root).is_none() {
        return Err(PackError::NoSuchNote);
    }
    meta.check()?;
    let ids = subtree(lib, root);
    if ids.len() > crate::MAX_NOTES {
        return Err(PackError::TooBig(format!("{} notes (at most {})", ids.len(), crate::MAX_NOTES)));
    }
    let key_of: HashMap<DocId, String> = ids.iter().enumerate().map(|(i, &id)| (id, note_key(i))).collect();
    let key_for_slug = |slug: &str| lib.id_for_slug(slug).and_then(|id| key_of.get(&id).cloned());
    let title_of = |id: DocId| lib.get(id).map(|d| shown_title(&d.title.text)).unwrap_or_else(|| "Untitled".into());

    let mut entries = Vec::new();
    let mut notes = Vec::new();
    let mut pictures: Vec<(PictureEntry, Vec<u8>)> = Vec::new();
    let mut left_out = Vec::new();
    for (i, &id) in ids.iter().enumerate() {
        let doc = lib.get(id).ok_or(PackError::NoSuchNote)?;
        let mut lost = LeftOut { key: note_key(i), ..Default::default() };
        let mut blocks = doc.blocks.clone();

        // Blocks a pack doesn't carry, and pictures: from the assets
        // folder by hash, from the web as they are, anything else (a path
        // on this Mac) left out.
        retain(&mut blocks, &mut |b| match &mut b.kind {
            BlockKind::Audio { .. } => {
                lost.recordings += 1;
                false
            }
            BlockKind::Columns => {
                lost.columns += 1;
                false
            }
            BlockKind::File { .. } => {
                lost.files += 1;
                false
            }
            BlockKind::Image { src, .. } => {
                if is_web(src) {
                    lost.web_pictures.push(src.clone());
                    return true;
                }
                let Some(path) = learning_skills_store::assets::path_in(assets, src) else {
                    lost.missing_pictures += 1;
                    return false;
                };
                let ext = src.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
                // An SVG isn't read here (it could crash this program): it's
                // checked by whoever reads the pack, the server too.
                let ok = std::fs::read(&path).ok().filter(|bytes| {
                    bytes.len() as u64 <= learning_skills_store::assets::max_bytes(&ext) && (learning_skills_store::assets::is_svg_ext(&ext) || learning_skills_store::assets::check_picture_as(bytes, &ext).is_ok())
                });
                let Some(bytes) = ok else {
                    lost.missing_pictures += 1;
                    return false;
                };
                let file = picture_file(&bytes, &ext);
                if !pictures.iter().any(|(p, _)| p.file == file) {
                    let sha256 = learning_skills_store::assets::sha256_hex(&bytes);
                    pictures.push((PictureEntry { file: file.clone(), sha256, bytes: bytes.len() as u64 }, bytes));
                }
                *src = format!("pictures/{file}");
                true
            }
            _ => true,
        });

        // Links: into the pack by key; out of it as plain text showing the
        // linked note's title (never its slug).
        let links_out = std::cell::RefCell::new(Vec::new());
        let mark = |l: &NoteLink, shown: &str| -> Mapped {
            let target = lib.id_for_slug(&l.note);
            let text = (shown == l.note).then(|| target.map(title_of).unwrap_or_else(|| "a note".into()));
            match key_for_slug(&l.note) {
                Some(k) => Mapped { link: Some(NoteLink { note: k, ..l.clone() }), text },
                None => {
                    links_out.borrow_mut().push(text.clone().unwrap_or_else(|| shown.to_string()));
                    Mapped { link: None, text }
                }
            }
        };
        let plain = |l: &NoteLink, alias: Option<&str>, _inner: &str| -> Mapped {
            let target = resolve(lib, &l.note);
            let shown = alias.map(str::to_string).unwrap_or_else(|| match target {
                Some(t) if lib.id_for_slug(&l.note).is_some() => title_of(t),
                _ => l.note.clone(),
            });
            match target.and_then(|t| key_of.get(&t).cloned()) {
                Some(k) => Mapped { link: Some(NoteLink { note: k, ..l.clone() }), text: Some(shown) },
                None => {
                    links_out.borrow_mut().push(shown.clone());
                    Mapped { link: None, text: Some(shown) }
                }
            }
        };
        map_texts(&mut blocks, &|t: &RichText| rewrite_text(t, &mark, &plain));
        lost.links_out = links_out.into_inner();

        let body = Document { blocks, ..Default::default() };
        notes.push(learning_skills_core::format::markdown::to_markdown(&body));
        let parent = (i > 0).then(|| lib.parent(id).and_then(|p| key_of.get(&p).cloned())).flatten();
        entries.push(NoteEntry { file: note_file(i), key: note_key(i), parent, title: title_line(doc) });
        if !lost.is_empty() {
            left_out.push(lost);
        }
    }
    let (pics, bytes): (Vec<_>, Vec<_>) = pictures.into_iter().unzip();
    let mut pack = Pack {
        manifest: Manifest { format: FORMAT, meta, notes: entries, pictures: pics, sha256: String::new() },
        notes,
        pictures: bytes,
    };
    pack.seal();
    pack.check()?;
    Ok(Built { pack, left_out })
}
