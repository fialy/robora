//! Packs on the phone (`docs/design/public-notes.md`): a note's subtree
//! built into a pack and previewed before anything is published; a
//! downloaded pack read and checked, then imported as a copy. The format
//! and every rule live in `learning_skills_packs`; this is the phone's
//! door to it. Nothing here touches the network.

use crate::{Engine, EngineError, guard};
use learning_skills_packs as packs;

/// What a pack says about itself (filled in by its author).
#[derive(Debug, Clone, PartialEq)]
pub struct PackMeta {
    pub title: String,
    pub description: String,
    /// One of `pack_subjects()`.
    pub subject: String,
    pub exam: Option<String>,
    /// A language code (`en`, `fr`, …).
    pub language: String,
    pub tags: Vec<String>,
    /// One of `pack_licences()`'s ids.
    pub licence: String,
    pub author: String,
}

/// A pack, as the sheet shows it before publishing (or before an import).
#[derive(Debug, Clone, PartialEq)]
pub struct PackPreview {
    /// The pack itself: publishing uploads exactly these bytes.
    pub zip: Vec<u8>,
    /// Its SHA-256 (hex), over everything in it.
    pub hash: String,
    pub meta: PackMeta,
    /// Every note, in tree order.
    pub notes: Vec<PackNote>,
    /// Every picture; `pack_picture` gives one to show.
    pub pictures: Vec<PackPicture>,
    /// What stayed out, by note (only notes that left something out; empty
    /// for a pack that was read).
    pub left_out: Vec<PackLeftOut>,
    /// What may be private, for the author to check.
    pub findings: Vec<PackFinding>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackNote {
    /// `p1`, `p2`, …
    pub key: String,
    /// `None` for the first note, the root.
    pub parent_key: Option<String>,
    pub title: String,
    /// The note as the pack holds it: links inside are `[[p2|…]]`, links
    /// out plain text.
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackPicture {
    /// Its name in the pack (`<hash>.<ext>`).
    pub file: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackLeftOut {
    pub key: String,
    pub recordings: u32,
    pub columns: u32,
    pub files: u32,
    /// Pictures whose file isn't here, or isn't one we take.
    pub missing_pictures: u32,
    /// Links to notes outside the pack, now plain text: what each showed.
    pub links_out: Vec<String>,
    /// Pictures from the web: they stay as their address.
    pub web_pictures: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackFinding {
    /// The note's key, or `pack` for the title, description and tags.
    pub key: String,
    /// The line in the note's Markdown, from 1 (0: the title).
    pub line: u32,
    /// `email`, `phone`, `token_link`, `iban`, `handle` or `local_path`;
    /// more may come.
    pub kind: String,
    /// What it is, in words ("an email address").
    pub label: String,
    /// What was found.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackImported {
    /// The copy of the pack's root.
    pub root_uid: String,
    pub notes: u32,
    pub pictures: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackLicence {
    pub id: String,
    /// As shown: "CC BY 4.0".
    pub name: String,
}

/// The subjects a pack can be filed under.
pub fn pack_subjects() -> Vec<String> {
    packs::SUBJECTS.iter().map(|s| s.to_string()).collect()
}

/// The licences a pack can carry; the first is the default.
pub fn pack_licences() -> Vec<PackLicence> {
    packs::LICENCES.iter().map(|id| PackLicence { id: id.to_string(), name: packs::licence_name(id).to_string() }).collect()
}

/// A thumbnail's longer side, at most.
const THUMB: u32 = 512;

impl From<PackMeta> for packs::Meta {
    fn from(m: PackMeta) -> Self {
        packs::Meta {
            title: m.title,
            description: m.description,
            subject: m.subject,
            exam: m.exam,
            language: m.language,
            tags: m.tags,
            licence: m.licence,
            author: m.author,
        }
    }
}

impl From<packs::Meta> for PackMeta {
    fn from(m: packs::Meta) -> Self {
        PackMeta {
            title: m.title,
            description: m.description,
            subject: m.subject,
            exam: m.exam,
            language: m.language,
            tags: m.tags,
            licence: m.licence,
            author: m.author,
        }
    }
}

/// How the phone and Neovim check a pack's SVGs: here, in this process,
/// as before (they draw none; the SVG helper is the Mac's and the
/// server's). The server has checked a published pack's SVGs already.
struct OwnCheck;

impl packs::SvgCheck for OwnCheck {
    fn check_svg(&self, bytes: &[u8]) -> Result<(), packs::SvgProblem> {
        learning_skills_pictures::svg::check(bytes).map_err(packs::SvgProblem::Bad)
    }
}

fn pack_error(e: packs::PackError) -> EngineError {
    match e {
        packs::PackError::NoSuchNote => EngineError::NotFound,
        e => EngineError::Other { message: e.to_string() },
    }
}

fn kind_id(k: packs::FindingKind) -> &'static str {
    use packs::FindingKind as K;
    match k {
        K::Email => "email",
        K::Phone => "phone",
        K::TokenLink => "token_link",
        K::Iban => "iban",
        K::Handle => "handle",
        K::LocalPath => "local_path",
    }
}

fn preview(pack: &packs::Pack, zip: Vec<u8>, left_out: Vec<packs::LeftOut>) -> PackPreview {
    let m = &pack.manifest;
    PackPreview {
        zip,
        hash: m.sha256.clone(),
        meta: m.meta.clone().into(),
        notes: m
            .notes
            .iter()
            .zip(&pack.notes)
            .map(|(n, md)| PackNote { key: n.key.clone(), parent_key: n.parent.clone(), title: n.title.clone(), markdown: md.clone() })
            .collect(),
        pictures: m.pictures.iter().map(|p| PackPicture { file: p.file.clone(), bytes: p.bytes }).collect(),
        left_out: left_out
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(|l| PackLeftOut {
                key: l.key,
                recordings: l.recordings as u32,
                columns: l.columns as u32,
                files: l.files as u32,
                missing_pictures: l.missing_pictures as u32,
                links_out: l.links_out,
                web_pictures: l.web_pictures,
            })
            .collect(),
        findings: packs::scan(pack)
            .into_iter()
            .map(|f| PackFinding { key: f.key, line: f.line as u32, kind: kind_id(f.kind).into(), label: f.kind.label().into(), text: f.text })
            .collect(),
    }
}

/// A picture made small for a preview: a PNG at most `THUMB` px on its
/// longer side, decoded within limits (the bytes come from outside). An
/// SVG as it is: the phone has no SVG renderer of its own.
fn thumbnail(file: &str, bytes: Vec<u8>) -> Result<Vec<u8>, EngineError> {
    use learning_skills_store::assets;
    let other = |m: String| EngineError::Other { message: m };
    let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if !assets::EXTS.contains(&ext.as_str()) || bytes.len() as u64 > assets::max_bytes(&ext) {
        return Err(other(format!("not a picture we take: {file:?}")));
    }
    assets::check_picture_as(&bytes, &ext).map_err(|e| other(e.to_string()))?;
    // A pack's drawing is someone else's: only what draws (as the whole
    // pack is checked when it's read).
    if ext == "svg" {
        learning_skills_pictures::svg::check_shared(&bytes).map_err(other)?;
        return Ok(bytes);
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| other(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| other(format!("the picture couldn't be read: {e}")))?;
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= THUMB {
        return Ok(bytes);
    }
    let width = ((THUMB as u64 * w as u64) / w.max(h) as u64).max(1) as u32;
    let small = learning_skills_pictures::scale_down(img, width).map_err(other)?;
    let mut out = std::io::Cursor::new(Vec::new());
    small.write_to(&mut out, image::ImageFormat::Png).map_err(|e| other(e.to_string()))?;
    Ok(out.into_inner())
}

/// Today as `YYYY-MM-DD` (UTC), for a copy's attribution.
impl Engine {
    /// The pack for note `uid` and everything under it, with what the
    /// author must see before publishing. Nothing is written.
    pub fn pack_build(&self, uid: String, meta: PackMeta) -> Result<PackPreview, EngineError> {
        self.with(|s| {
            let id = s.id(&uid)?;
            let built = packs::build(&s.lib, id, &s.assets, meta.into()).map_err(pack_error)?;
            built.pack.check_svgs(&OwnCheck).map_err(pack_error)?;
            let zip = built.pack.to_zip().map_err(pack_error)?;
            Ok(preview(&built.pack, zip, built.left_out))
        })
    }

    /// A downloaded pack, checked and shown. Nothing is written.
    pub fn pack_read(&self, zip: Vec<u8>) -> Result<PackPreview, EngineError> {
        guard(|| {
            let pack = packs::Pack::from_zip(&zip, &OwnCheck).map_err(pack_error)?;
            Ok(preview(&pack, zip, Vec::new()))
        })
    }

    /// One of a pack's pictures, small, for its preview (`thumbnail`):
    /// only a picture the pack lists, with its hash right.
    pub fn pack_picture(&self, zip: Vec<u8>, file: String) -> Result<Vec<u8>, EngineError> {
        crate::capped("picture's name", &file, crate::caps::FILE_NAME)?;
        guard(|| {
            let bytes = packs::Pack::picture_from_zip(&zip, &file).map_err(pack_error)?;
            thumbnail(&file, bytes)
        })
    }

    /// The pack imported as a copy, under note `under_uid` (or at the
    /// top): new notes, new ids, links only among the copies, and its
    /// pictures waiting to go to the hub. Nothing changes if the pack is
    /// refused.
    pub fn pack_import(&self, zip: Vec<u8>, under_uid: Option<String>) -> Result<PackImported, EngineError> {
        // Checked before the lock: reading a big pack takes a moment.
        let pack = guard(|| packs::Pack::from_zip(&zip, &OwnCheck).map_err(pack_error))?;
        self.with(|s| {
            let under = under_uid.as_deref().map(|u| s.id(u)).transpose()?;
            let got = packs::import(&mut s.lib, &pack, under, &s.assets, learning_skills_store::now(), None).map_err(pack_error)?;
            // Before the save, whose pass would take them for pictures
            // that came from the hub.
            for name in &got.pictures {
                learning_skills_store::assets::record_added(&s.conn, name).map_err(|e| EngineError::Other { message: e.to_string() })?;
            }
            s.save()?;
            Ok(PackImported { root_uid: s.uid(got.root), notes: got.notes.len() as u32, pictures: got.pictures.len() as u32 })
        })
    }
}
