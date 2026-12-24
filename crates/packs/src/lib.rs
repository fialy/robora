//! Packs: a note and everything under it, as a zip of Markdown and
//! pictures (`docs/design/public-notes.md` §2). A pack is built from a
//! library (`build`), checked for private data (`scan`), written and read
//! as a zip (`Pack::to_zip`, `Pack::from_zip`), and imported as a copy
//! (`import`). Local only: nothing here touches the network.
//!
//! What a pack never holds: the author's slugs, block ids or file paths.
//! Notes have pack-local keys (`p1`, `p2`, …); a link inside the pack is
//! `[[p7]]`; a link out of it is plain text; a picture is named by its
//! content's hash.

mod build;
mod import;
mod link;
mod rewrite;
mod scan;

pub use build::{Built, LeftOut, build};
pub use import::{Imported, import};
pub use link::{APP_SCHEME, is_pack_id, pack_from_link, pack_link};
pub use scan::{Finding, FindingKind, scan};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

/// The format this code writes and reads.
pub const FORMAT: u32 = 1;
pub const MAX_NOTES: usize = 2000;
/// All the notes' Markdown together.
pub const MAX_TEXT_BYTES: u64 = 20 * 1024 * 1024;
/// One note's Markdown.
pub const MAX_NOTE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_PICTURES_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_PICTURES: usize = 1000;
/// SVG drawings in one pack, at most: each is read by the SVG helper when
/// the pack is read, one at a time, so a pack can't hold it for long.
pub const MAX_SVGS: usize = 200;
pub const MAX_TITLE: usize = 300;
pub const MAX_DESCRIPTION: usize = 500;
pub const MAX_TAGS: usize = 5;
pub const MAX_TAG: usize = 40;
pub const MAX_EXAM: usize = 100;
pub const MAX_AUTHOR: usize = 60;
/// The zip itself: the limits above, plus room for its own records.
pub const MAX_ZIP_BYTES: u64 = MAX_TEXT_BYTES + MAX_PICTURES_BYTES + 4 * 1024 * 1024;

/// Subjects (owner, 2026-12-20: a short fixed list, plus tags).
pub const SUBJECTS: &[&str] = &["maths", "science", "languages", "computing", "history", "arts", "business", "practical", "other"];
/// Licences (`public-notes.md` §7); the first is the default.
pub const LICENCES: &[&str] = &["CC-BY-4.0", "CC-BY-SA-4.0", "CC-BY-NC-4.0", "personal-use"];

/// A licence as shown in a copy's attribution.
/// Unix seconds as "20 December 2026" (UTC): the date a copy was
/// downloaded, as its attribution says it on every device.
pub fn long_date(secs: i64) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

pub fn licence_name(code: &str) -> &'static str {
    match code {
        "CC-BY-4.0" => "CC BY 4.0",
        "CC-BY-SA-4.0" => "CC BY-SA 4.0",
        "CC-BY-NC-4.0" => "CC BY-NC 4.0",
        _ => "personal use only",
    }
}

/// What the author says about the pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub title: String,
    pub description: String,
    pub subject: String,
    pub exam: Option<String>,
    pub language: String,
    pub tags: Vec<String>,
    pub licence: String,
    pub author: String,
}

/// One note in the pack, in tree order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteEntry {
    /// `notes/<file>`: `0001.md`, `0002.md`, … in this order.
    pub file: String,
    /// `p1`, `p2`, …: what links inside the pack point at.
    pub key: String,
    /// The parent's key; `None` only for the first note, the root.
    pub parent: Option<String>,
    pub title: String,
}

/// One picture: `pictures/<file>`, named `<first 32 hex of its SHA-256>.<ext>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureEntry {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Where a copy came from, kept beside the pack rather than in it: the
/// server's id for the pack and the version downloaded.
#[derive(Debug, Clone, PartialEq)]
pub struct Origin {
    pub id: String,
    pub version: u32,
}

/// `pack.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    // No id or version: the server keeps those apart (its tables, the
    // download's headers), so the hash is the content only and the one the
    // author previews is the one stored and checked.
    #[serde(flatten)]
    pub meta: Meta,
    pub notes: Vec<NoteEntry>,
    pub pictures: Vec<PictureEntry>,
    /// Over the manifest (this field empty) and every file (`hash`).
    pub sha256: String,
}

/// A pack in memory: the manifest, each note's Markdown (in the
/// manifest's order), each picture's bytes (likewise).
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub manifest: Manifest,
    pub notes: Vec<String>,
    pub pictures: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PackError {
    /// The pack isn't one we take; nothing was changed. The text says why.
    Invalid(String),
    /// Over a limit; nothing was changed.
    TooBig(String),
    /// The note to build from, or to import under, isn't there.
    NoSuchNote,
    /// Reading or writing a file failed.
    Io(String),
    /// More SVG drawings than `MAX_SVGS`; nothing was changed.
    TooManySvgs(usize),
    /// The reader's check said this SVG isn't one we take; nothing was
    /// changed.
    BadSvg { file: String, why: String },
    /// Its SVGs couldn't be checked just now (the helper is busy or
    /// couldn't start): that says nothing about the pack. Try again.
    TryLater(String),
    /// Its SVGs took longer to check than the reader allows a pack;
    /// nothing was changed.
    TooSlow,
}

/// What a reader's check says of one SVG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SvgProblem {
    /// Not a drawing we take (it crashed the helper, took too long, has
    /// no size).
    Bad(String),
    /// It couldn't be checked now; says nothing about the drawing.
    Unavailable(String),
    /// The reader's time for this pack's drawings is used up.
    TooSlow,
}

/// How whoever reads a pack checks its SVGs: the Mac and the server by
/// their SVG helper, the phone by its own check. This crate never reads
/// an SVG itself (docs/tasks/svg-packs.md).
pub trait SvgCheck {
    fn check_svg(&self, bytes: &[u8]) -> Result<(), SvgProblem>;
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackError::Invalid(s) => write!(f, "not a pack we can take: {s}"),
            PackError::TooBig(s) => write!(f, "the pack is too big: {s}"),
            PackError::NoSuchNote => write!(f, "there's no such note"),
            PackError::Io(s) => write!(f, "{s}"),
            PackError::TooManySvgs(n) => write!(f, "the pack has {n} SVG drawings; at most {MAX_SVGS}"),
            PackError::BadSvg { file, why } => write!(f, "not a pack we can take: picture {file} isn't a picture we take ({why})"),
            PackError::TryLater(s) => write!(f, "its drawings can't be checked just now ({s}); try again"),
            PackError::TooSlow => write!(f, "its drawings take too long to check"),
        }
    }
}

impl std::error::Error for PackError {}

fn invalid(s: impl Into<String>) -> PackError {
    PackError::Invalid(s.into())
}

/// The note file for the `i`-th note (from 0).
/// A pack's zip, from anyone, opened for reading. Before its directory is
/// read: its size, and its count of files from the zip's last record,
/// which must end the bytes (no zip comment, nothing after it, no zip64:
/// a pack never needs them, and so this count is the one the zip reader
/// goes by). After: as many files as that count, so no name is there
/// twice (the reader keeps one copy of a name, and unzip tools differ in
/// which; the zip is served as it was sent).
fn open_zip(bytes: &[u8]) -> Result<zip::ZipArchive<std::io::Cursor<&[u8]>>, PackError> {
    if bytes.len() as u64 > MAX_ZIP_BYTES {
        return Err(PackError::TooBig(format!("{} bytes", bytes.len())));
    }
    // The end of central directory record: 22 bytes, its comment empty.
    let end = bytes.len().checked_sub(22).map(|at| &bytes[at..]).filter(|e| e[..4] == [0x50, 0x4b, 0x05, 0x06] && e[20..] == [0, 0]);
    let Some(end) = end else { return Err(invalid("not a pack's zip: it doesn't end with the zip's last record")) };
    let (here, total) = (u16::from_le_bytes([end[8], end[9]]), u16::from_le_bytes([end[10], end[11]]));
    // A zip64 locator (20 bytes, just before the last record) would have
    // a reader take its count from the zip64 record instead: refused too.
    let locator = bytes.len() >= 42 && bytes[bytes.len() - 42..bytes.len() - 38] == [0x50, 0x4b, 0x06, 0x07];
    if here != total || total == u16::MAX || locator {
        return Err(invalid("not a pack's zip: a zip64 or split zip"));
    }
    let files = usize::from(total);
    if files > 1 + MAX_NOTES + MAX_PICTURES {
        return Err(PackError::TooBig(format!("{files} files")));
    }
    let z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| invalid(format!("not a zip: {e}")))?;
    if z.len() != files {
        return Err(invalid("a file is in the zip twice"));
    }
    Ok(z)
}

pub fn note_file(i: usize) -> String {
    format!("{:04}.md", i + 1)
}

/// The key for the `i`-th note (from 0).
pub fn note_key(i: usize) -> String {
    format!("p{}", i + 1)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A picture's name in a pack: its content's hash and its extension.
pub fn picture_file(bytes: &[u8], ext: &str) -> String {
    format!("{}.{}", &hex(&Sha256::digest(bytes))[..32], ext.to_ascii_lowercase())
}

/// Text from the author: one line, no control characters, at most `max`
/// characters.
fn check_line(what: &str, s: &str, max: usize, may_be_empty: bool) -> Result<(), PackError> {
    if s.chars().count() > max {
        return Err(invalid(format!("the {what} is longer than {max} characters")));
    }
    if s.chars().any(char::is_control) {
        return Err(invalid(format!("the {what} has a line break or a control character")));
    }
    if !may_be_empty && s.trim().is_empty() {
        return Err(invalid(format!("the {what} is empty")));
    }
    Ok(())
}

impl Meta {
    /// Every field within its limits, from its list where it has one.
    pub fn check(&self) -> Result<(), PackError> {
        check_line("title", &self.title, MAX_TITLE, false)?;
        if self.description.chars().count() > MAX_DESCRIPTION {
            return Err(invalid(format!("the description is longer than {MAX_DESCRIPTION} characters")));
        }
        if self.description.chars().any(|c| c.is_control() && c != '\n') {
            return Err(invalid("the description has a control character"));
        }
        if !SUBJECTS.contains(&self.subject.as_str()) {
            return Err(invalid(format!("unknown subject: {:?}", self.subject)));
        }
        if let Some(e) = &self.exam {
            check_line("exam", e, MAX_EXAM, false)?;
        }
        let lang_ok = (2..=12).contains(&self.language.len()) && self.language.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !lang_ok {
            return Err(invalid(format!("not a language code: {:?}", self.language)));
        }
        if self.tags.len() > MAX_TAGS {
            return Err(invalid(format!("more than {MAX_TAGS} tags")));
        }
        for t in &self.tags {
            check_line("tag", t, MAX_TAG, false)?;
        }
        if !LICENCES.contains(&self.licence.as_str()) {
            return Err(invalid(format!("unknown licence: {:?}", self.licence)));
        }
        check_line("author's name", &self.author, MAX_AUTHOR, true)
    }
}

impl Manifest {
    /// The tree is well formed: keys `p1…pN` in order, the first note the
    /// only root, every other note's parent an earlier note (so there's no
    /// cycle and no missing parent). Pictures named by their hash, each once.
    pub fn check(&self) -> Result<(), PackError> {
        if self.format != FORMAT {
            return Err(invalid(format!("format {} (this app reads format {FORMAT})", self.format)));
        }
        self.meta.check()?;
        if self.notes.is_empty() {
            return Err(invalid("no notes"));
        }
        if self.notes.len() > MAX_NOTES {
            return Err(PackError::TooBig(format!("more than {MAX_NOTES} notes")));
        }
        let svgs = self.pictures.iter().filter(|p| learning_skills_store::assets::is_svg_ext(p.file.rsplit_once('.').map_or("", |(_, e)| e))).count();
        if svgs > MAX_SVGS {
            return Err(PackError::TooManySvgs(svgs));
        }
        for (i, n) in self.notes.iter().enumerate() {
            if n.key != note_key(i) || n.file != note_file(i) {
                return Err(invalid(format!("note {} is out of order", i + 1)));
            }
            check_line("note's title", &n.title, MAX_TITLE, true)?;
            match (&n.parent, i) {
                (None, 0) => {}
                (None, _) => return Err(invalid(format!("{:?} has no parent; only the first note may be the root", n.key))),
                (Some(_), 0) => return Err(invalid("the first note has a parent")),
                (Some(p), _) => {
                    // An earlier note: keys are p1…pN in order, so a
                    // parent's number is below this one's.
                    let before = self.notes[..i].iter().any(|e| &e.key == p);
                    if !before {
                        return Err(invalid(format!("{:?}'s parent {p:?} isn't an earlier note in the pack", n.key)));
                    }
                }
            }
        }
        if self.pictures.len() > MAX_PICTURES {
            return Err(PackError::TooBig(format!("more than {MAX_PICTURES} pictures")));
        }
        let mut total = 0u64;
        for (i, p) in self.pictures.iter().enumerate() {
            let (stem, ext) = p.file.rsplit_once('.').ok_or_else(|| invalid(format!("picture {:?} has no extension", p.file)))?;
            let hex_ok = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if !hex_ok(stem, 32) || !hex_ok(&p.sha256, 64) || !p.sha256.starts_with(stem) {
                return Err(invalid(format!("picture {:?} isn't named by its hash", p.file)));
            }
            if !learning_skills_store::assets::EXTS.contains(&ext) || learning_skills_store::assets::valid_name(&p.file).is_err() {
                return Err(invalid(format!("not a picture name: {:?}", p.file)));
            }
            if p.bytes > learning_skills_store::assets::max_bytes(ext) {
                return Err(PackError::TooBig(format!("picture {:?} is {} bytes", p.file, p.bytes)));
            }
            if self.pictures[..i].iter().any(|q| q.file == p.file) {
                return Err(invalid(format!("picture {:?} is listed twice", p.file)));
            }
            total += p.bytes;
        }
        if total > MAX_PICTURES_BYTES {
            return Err(PackError::TooBig(format!("{total} bytes of pictures")));
        }
        Ok(())
    }

    /// The manifest as hashed: `sha256` empty.
    fn hashed_json(&self) -> Vec<u8> {
        let mut m = self.clone();
        m.sha256.clear();
        serde_json::to_vec(&m).unwrap_or_default()
    }
}

impl Pack {
    /// The hash over the manifest and every file, in a fixed order.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"lskills-pack\n");
        h.update(self.manifest.hashed_json());
        let notes = self.manifest.notes.iter().map(|n| &n.file).zip(self.notes.iter().map(|s| s.as_bytes()));
        let pictures = self.manifest.pictures.iter().map(|p| &p.file).zip(self.pictures.iter().map(|b| b.as_slice()));
        for (name, bytes) in notes.chain(pictures) {
            h.update(format!("\n{name}\n{}\n", bytes.len()));
            h.update(bytes);
        }
        hex(&h.finalize())
    }

    /// Everything a reader checks but its SVGs' contents: the manifest,
    /// the files against it, the limits (an SVG's size and their number
    /// too) and the hash. The SVGs' contents: `check_svgs`, which
    /// `from_zip` does.
    pub fn check(&self) -> Result<(), PackError> {
        self.manifest.check()?;
        if self.notes.len() != self.manifest.notes.len() || self.pictures.len() != self.manifest.pictures.len() {
            return Err(invalid("the files don't match the list"));
        }
        let mut text = 0u64;
        for (n, md) in self.manifest.notes.iter().zip(&self.notes) {
            if md.len() as u64 > MAX_NOTE_BYTES {
                return Err(PackError::TooBig(format!("note {:?} is {} bytes", n.key, md.len())));
            }
            text += md.len() as u64;
        }
        if text > MAX_TEXT_BYTES {
            return Err(PackError::TooBig(format!("{text} bytes of text")));
        }
        for (p, bytes) in self.manifest.pictures.iter().zip(&self.pictures) {
            let ext = p.file.rsplit_once('.').map_or("", |(_, e)| e);
            if bytes.len() as u64 != p.bytes || hex(&Sha256::digest(bytes)) != p.sha256 {
                return Err(invalid(format!("picture {:?} isn't the one listed", p.file)));
            }
            if learning_skills_store::assets::is_svg_ext(ext) {
                if bytes.len() as u64 > learning_skills_store::assets::max_bytes(ext) {
                    return Err(invalid(format!("picture {:?} is too big", p.file)));
                }
            } else {
                learning_skills_store::assets::check_picture_as(bytes, ext).map_err(|_| invalid(format!("picture {:?} isn't a picture we take", p.file)))?;
            }
        }
        if self.hash() != self.manifest.sha256 {
            return Err(invalid("its hash doesn't match: it was changed or cut short"));
        }
        Ok(())
    }

    /// Each SVG drawing, in the pack's order: first what it may hold, as
    /// one from someone else (`svg::check_shared`: only what draws; read
    /// as XML here, never drawn), then the reader's check (`SvgCheck`).
    /// The first bad one refuses the pack, and names it.
    pub fn check_svgs(&self, svgs: &dyn SvgCheck) -> Result<(), PackError> {
        for (p, bytes) in self.manifest.pictures.iter().zip(&self.pictures) {
            if !learning_skills_store::assets::is_svg_ext(p.file.rsplit_once('.').map_or("", |(_, e)| e)) {
                continue;
            }
            if let Err(why) = learning_skills_pictures::svg::check_shared(bytes) {
                return Err(PackError::BadSvg { file: p.file.clone(), why });
            }
            match svgs.check_svg(bytes) {
                Ok(()) => {}
                Err(SvgProblem::Bad(why)) => return Err(PackError::BadSvg { file: p.file.clone(), why }),
                Err(SvgProblem::Unavailable(why)) => return Err(PackError::TryLater(why)),
                Err(SvgProblem::TooSlow) => return Err(PackError::TooSlow),
            }
        }
        Ok(())
    }

    /// The pack's hash set: call after building or changing it.
    pub fn seal(&mut self) {
        self.manifest.sha256 = self.hash();
    }

    /// The zip: `pack.json`, then `notes/…`, then `pictures/…`.
    pub fn to_zip(&self) -> Result<Vec<u8>, PackError> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let io = |e: &dyn std::fmt::Display| PackError::Io(format!("the pack couldn't be written: {e}"));
        let json = serde_json::to_vec_pretty(&self.manifest).map_err(|e| io(&e))?;
        w.start_file("pack.json", deflate).map_err(|e| io(&e))?;
        w.write_all(&json).map_err(|e| io(&e))?;
        for (n, md) in self.manifest.notes.iter().zip(&self.notes) {
            w.start_file(format!("notes/{}", n.file), deflate).map_err(|e| io(&e))?;
            w.write_all(md.as_bytes()).map_err(|e| io(&e))?;
        }
        for (p, bytes) in self.manifest.pictures.iter().zip(&self.pictures) {
            w.start_file(format!("pictures/{}", p.file), stored).map_err(|e| io(&e))?;
            w.write_all(bytes).map_err(|e| io(&e))?;
        }
        Ok(w.finish().map_err(|e| io(&e))?.into_inner())
    }

    /// A pack from a zip, from anyone: every entry must be one the
    /// manifest lists (no other files, folders or paths), each read only
    /// up to its limit, and the whole pack checked (`check`), its SVGs by
    /// the reader's `svgs` (`check_svgs`).
    pub fn from_zip(bytes: &[u8], svgs: &dyn SvgCheck) -> Result<Pack, PackError> {
        let mut z = open_zip(bytes)?;
        let read = |z: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str, max: u64| -> Result<Vec<u8>, PackError> {
            let f = z.by_name(name).map_err(|_| invalid(format!("{name:?} is missing")))?;
            let mut out = Vec::new();
            f.take(max + 1).read_to_end(&mut out).map_err(|e| invalid(format!("{name:?} couldn't be read: {e}")))?;
            if out.len() as u64 > max {
                return Err(PackError::TooBig(format!("{name:?} is over {max} bytes")));
            }
            Ok(out)
        };
        let json = read(&mut z, "pack.json", 4 * 1024 * 1024)?;
        let manifest: Manifest = serde_json::from_slice(&json).map_err(|e| invalid(format!("pack.json: {e}")))?;
        manifest.check()?;
        // Exactly the files listed, each once.
        let mut expected: Vec<String> = vec!["pack.json".into()];
        expected.extend(manifest.notes.iter().map(|n| format!("notes/{}", n.file)));
        expected.extend(manifest.pictures.iter().map(|p| format!("pictures/{}", p.file)));
        let mut names: Vec<String> = z.file_names().map(str::to_string).collect();
        names.sort();
        let mut want = expected.clone();
        want.sort();
        if names != want {
            let extra: Vec<&String> = names.iter().filter(|n| !want.contains(n)).take(3).collect();
            return Err(invalid(if extra.is_empty() { "a listed file is missing".to_string() } else { format!("files it doesn't list: {extra:?}") }));
        }
        let mut notes = Vec::with_capacity(manifest.notes.len());
        let mut text = 0u64;
        for n in &manifest.notes {
            let b = read(&mut z, &format!("notes/{}", n.file), MAX_NOTE_BYTES)?;
            text += b.len() as u64;
            if text > MAX_TEXT_BYTES {
                return Err(PackError::TooBig(format!("over {MAX_TEXT_BYTES} bytes of text")));
            }
            notes.push(String::from_utf8(b).map_err(|_| invalid(format!("{:?} isn't UTF-8 text", n.file)))?);
        }
        let mut pictures = Vec::with_capacity(manifest.pictures.len());
        for p in &manifest.pictures {
            pictures.push(read(&mut z, &format!("pictures/{}", p.file), p.bytes)?);
        }
        let pack = Pack { manifest, notes, pictures };
        pack.check()?;
        pack.check_svgs(svgs)?;
        Ok(pack)
    }

    /// One picture from a pack's zip, for a preview's thumbnail, without
    /// reading the rest: only a picture `pack.json` lists, read up to its
    /// listed size, and refused unless its hash is the listed one. The
    /// listing is checked as `from_zip` checks it first, and the read
    /// never goes past a picture's limit, whatever the listing says.
    pub fn picture_from_zip(bytes: &[u8], file: &str) -> Result<Vec<u8>, PackError> {
        let mut z = open_zip(bytes)?;
        let mut json = Vec::new();
        z.by_name("pack.json")
            .map_err(|_| invalid("pack.json is missing"))?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut json)
            .map_err(|e| invalid(format!("pack.json couldn't be read: {e}")))?;
        let manifest: Manifest = serde_json::from_slice(&json).map_err(|e| invalid(format!("pack.json: {e}")))?;
        manifest.check()?;
        let entry = manifest.pictures.iter().find(|p| p.file == file).ok_or_else(|| invalid(format!("the pack lists no picture {file:?}")))?;
        let ext = entry.file.rsplit_once('.').map_or("", |(_, e)| e);
        let most = entry.bytes.min(learning_skills_store::assets::max_bytes(ext));
        let mut out = Vec::new();
        z.by_name(&format!("pictures/{}", entry.file))
            .map_err(|_| invalid(format!("{:?} is missing", entry.file)))?
            .take(most.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| invalid(format!("{:?} couldn't be read: {e}", entry.file)))?;
        if out.len() as u64 != entry.bytes || learning_skills_store::assets::sha256_hex(&out) != entry.sha256 {
            return Err(invalid(format!("{:?}: its hash or size isn't the listed one", entry.file)));
        }
        Ok(out)
    }
}
