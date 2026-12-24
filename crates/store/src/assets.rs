//! Pictures in the library: files in the `assets` folder next to the
//! database, named by `store_image_in` (a random id in front, so names are
//! unique) and never changed once written.
//!
//! - Checking and naming (`store_image_in`, `EXTS`, the size limits): the
//!   same on the Mac, the phone and the hub.
//! - The `assets` table: one row per file name a note refers to or this
//!   device has, with its SHA-256. `have = 0`: a note refers to it but the
//!   file isn't here yet. `pushed = 0`: made here, the hub doesn't have it.
//! - File names that come from outside (the hub's `/v1/assets/<name>`) are
//!   checked by `valid_name` before they become a path.
//!
//! Files are never deleted here.

use learning_skills_core::{Block, BlockKind};
use learning_skills_pictures::svg;
use rusqlite::{Connection, OptionalExtension, params};
use std::fmt;
use std::path::{Path, PathBuf};

/// The largest SVG taken: it's text, and 2 MB of it is already a very big
/// drawing.
pub const MAX_SVG_BYTES: u64 = svg::MAX_SVG_BYTES;

/// The largest picture the app takes.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// File extensions the app takes, lowercase.
pub const EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg"];

/// The most a recording may be (the researcher, for the owner,
/// 2026-12-22): a lecture fits. The Mac records AAC, 44.1 kHz mono; Apple's
/// encoder at those settings writes about 64 kbit/s, some 480 KB a minute
/// (measured with `afconvert -d aac` on a minute of noise, not with the
/// recorder itself), so this is about 7 hours.
pub const MAX_RECORDING_BYTES: u64 = 200 * 1024 * 1024;

/// A recording over this (about 44 minutes) syncs only on Wi-Fi, so a long
/// one never goes over mobile data.
pub const WIFI_ONLY_OVER: u64 = 20 * 1024 * 1024;

/// The extension of recordings (`audio/`), beside the pictures' `EXTS`.
pub const RECORDING_EXT: &str = "m4a";

/// A recording's extension (any case).
pub fn is_recording(ext: &str) -> bool {
    ext.eq_ignore_ascii_case(RECORDING_EXT)
}

/// The size limit for a file of extension `ext`: SVG is text, and 2 MB
/// of it is already a very big drawing; a recording has its own.
pub fn max_bytes(ext: &str) -> u64 {
    if is_svg_ext(ext) {
        MAX_SVG_BYTES
    } else if is_recording(ext) {
        MAX_RECORDING_BYTES
    } else {
        MAX_BYTES
    }
}

pub fn is_svg_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("svg")
}

/// Whether the file at `path` is an SVG (by its extension).
pub fn is_svg(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(is_svg_ext)
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImageError {
    /// Not one of `EXTS` (the extension, as given).
    Format(String),
    /// Over its limit (`max_bytes`): its size, and the limit.
    TooBig(u64, u64),
    /// The bytes aren't a picture in one of the taken formats (a renamed
    /// text file, a broken download).
    NotAPicture,
    /// The bytes aren't a recording (an M4A with AAC sound).
    NotARecording,
    /// The file couldn't be read or the copy written.
    Unreadable(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(ext) if ext.is_empty() => write!(f, "not a picture (png, jpg, gif, webp or svg)"),
            Self::Format(ext) => write!(f, "{:?} isn't taken (png, jpg, gif, webp or svg)", format!(".{ext}")),
            Self::TooBig(n, max) => {
                write!(f, "too big ({:.1} MB; at most {} MB)", *n as f64 / 1_048_576., max / 1_048_576)
            }
            Self::NotAPicture => write!(f, "not a readable picture"),
            Self::NotARecording => write!(f, "not a readable recording"),
            Self::Unreadable(e) => write!(f, "couldn't be read ({e})"),
        }
    }
}

/// Whether `p`'s extension is one the app takes.
pub fn is_picture_name(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Check picture bytes and copy them into the `assets` folder. `name` is
/// the original file's name without its extension (a picked or dropped
/// file), `None` for a pasted screenshot. Returns the `src` to store: the
/// file's name, relative to the assets folder.
pub fn store_image_in(assets: &Path, bytes: &[u8], ext: &str, name: Option<&str>) -> Result<String, ImageError> {
    let ext = ext.to_ascii_lowercase();
    if !EXTS.contains(&ext.as_str()) {
        return Err(ImageError::Format(ext));
    }
    if bytes.len() as u64 > max_bytes(&ext) {
        return Err(ImageError::TooBig(bytes.len() as u64, max_bytes(&ext)));
    }
    check_picture_as(bytes, &ext)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    // `<8 hex>-<name>.<ext>`, the name cut (at a character) to fit
    // `valid_name`'s limit for this extension.
    let room = name_limit(&ext).saturating_sub(10 + ext.len());
    let file = match name.map(clean_name).map(|n| cut_to(&n, room).trim_end().to_string()).filter(|n| !n.is_empty()) {
        Some(n) => format!("{}-{n}.{ext}", &id[..8]),
        None => format!("{}.{ext}", uuid::Uuid::new_v4()),
    };
    std::fs::create_dir_all(assets).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    std::fs::write(assets.join(&file), bytes).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    Ok(file)
}

/// An SVG drawing stored as `<short hash>.svg` in `assets`: the same
/// drawing twice is one file. Checked first (size, parses).
pub fn store_svg_in(assets: &Path, bytes: &[u8]) -> Result<String, ImageError> {
    if bytes.len() as u64 > MAX_SVG_BYTES {
        return Err(ImageError::TooBig(bytes.len() as u64, MAX_SVG_BYTES));
    }
    svg::check(bytes).map_err(|_| ImageError::NotAPicture)?;
    let file = format!("{}.svg", svg::short_hash(bytes));
    std::fs::create_dir_all(assets).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    let dest = assets.join(&file);
    if !dest.is_file() {
        std::fs::write(&dest, bytes).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    }
    Ok(file)
}

/// `check_picture` for a file of extension `ext`: an SVG must parse.
pub fn check_picture_as(bytes: &[u8], ext: &str) -> Result<(), ImageError> {
    if is_svg_ext(ext) {
        svg::check(bytes).map_err(|_| ImageError::NotAPicture)
    } else {
        check_picture(bytes)
    }
}

/// `check_picture_as`, or for a recording (`.m4a`) `audio::check_m4a`.
pub fn check_file_as(bytes: &[u8], ext: &str) -> Result<(), ImageError> {
    if is_recording(ext) {
        crate::audio::check_m4a(bytes).map_err(|_| ImageError::NotARecording)
    } else {
        check_picture_as(bytes, ext)
    }
}

/// Really a picture, in a taken format: its header gives a size.
fn check_picture(bytes: &[u8]) -> Result<(), ImageError> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ImageError::NotAPicture)?;
    let taken = matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::Gif | image::ImageFormat::WebP)
    );
    if !taken {
        return Err(ImageError::NotAPicture);
    }
    let (w, h) = reader.into_dimensions().map_err(|_| ImageError::NotAPicture)?;
    if w == 0 || h == 0 {
        return Err(ImageError::NotAPicture);
    }
    Ok(())
}

/// A file name part safe in the assets folder: no `/ \ :` or control
/// characters (each becomes `-`), no leading dot, at most 80 characters.
pub fn clean_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '-' } else { c })
        .collect();
    s.trim().trim_start_matches('.').trim().chars().take(80).collect::<String>().trim_end().to_string()
}

/// A picture file (picked, dropped or copied in the Finder), stored in
/// `assets`. The size is checked before reading it.
pub fn store_file_in(assets: &Path, path: &Path) -> Result<String, ImageError> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !EXTS.contains(&ext.as_str()) {
        return Err(ImageError::Format(ext));
    }
    let size = std::fs::metadata(path).map_err(|e| ImageError::Unreadable(e.to_string()))?.len();
    if size > max_bytes(&ext) {
        return Err(ImageError::TooBig(size, max_bytes(&ext)));
    }
    let bytes = std::fs::read(path).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    store_image_in(assets, &bytes, &ext, path.file_stem().and_then(|s| s.to_str()))
}


// ---- the assets table ----

/// The `assets` folder of the database `conn` is open on (`None` in
/// memory).
pub fn assets_dir(conn: &Connection) -> Option<PathBuf> {
    let db = conn.path().filter(|p| !p.is_empty())?;
    Some(Path::new(db).parent()?.join("assets"))
}

/// SHA-256 of `bytes`, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A file's `sha256_hex` and size, read through a small buffer (a
/// recording may be 200 MiB).
pub fn sha256_file(path: &Path) -> std::io::Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 << 10];
    let mut size = 0u64;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                h.update(&buf[..n]);
                size += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), size))
}

/// The MIME type of a picture extension of `EXTS`, or a recording's.
pub fn mime(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "m4a" => "audio/mp4",
        _ => "application/octet-stream",
    }
}

fn ext_of(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, e)| e)
}

/// The most bytes a picture's file name may have (`valid_name`); an
/// SVG's has 4 fewer, so its drawing (`<name>.png`) fits too.
pub const MAX_NAME_BYTES: usize = 200;

/// The most bytes a picture name with extension `ext` may have.
fn name_limit(ext: &str) -> usize {
    if is_svg_ext(&ext.to_ascii_lowercase()) { MAX_NAME_BYTES - ".png".len() } else { MAX_NAME_BYTES }
}

/// `s`, at most `bytes` long, cut at a character's edge.
fn cut_to(s: &str, bytes: usize) -> &str {
    let mut end = bytes.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A file name from outside (a URL, a request) that's safe as a path in
/// the assets folder: one component (no `/`, `\\`, `:`, NUL, control
/// characters or leading `.`), at most `MAX_NAME_BYTES` (an SVG's 4
/// fewer, for its drawing's `.png`), with an extension of `EXTS`.
pub fn valid_name(name: &str) -> Result<(), String> {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    if name.is_empty() || name.len() > name_limit(ext) {
        return Err(format!("a name of 1 to {} bytes", name_limit(ext)));
    }
    if name.starts_with('.') {
        return Err("no leading dot".into());
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control()) {
        return Err("one plain file name".into());
    }
    let (stem, ext) = name.rsplit_once('.').ok_or("no extension")?;
    if stem.is_empty() || !EXTS.contains(&ext.to_ascii_lowercase().as_str()) {
        return Err(format!("not a picture name ({:?})", format!(".{ext}")));
    }
    Ok(())
}

/// A synced file's name: a picture's (`valid_name`), or a recording's, a
/// bare `.m4a` name with the same rules (one component, no leading dot,
/// at most `MAX_NAME_BYTES`).
pub fn valid_file_name(name: &str) -> Result<(), String> {
    if !is_recording(ext_of(name)) {
        return valid_name(name);
    }
    if name.contains('/') || name.len() > MAX_NAME_BYTES || crate::audio::file_name(name) != Some(name) {
        return Err(format!("a recording's name: one plain .m4a name of at most {MAX_NAME_BYTES} bytes"));
    }
    Ok(())
}

/// The `audio` folder of the database `conn` is open on: recordings,
/// beside `assets/` (`None` in memory).
pub fn audio_dir(conn: &Connection) -> Option<PathBuf> {
    Some(assets_dir(conn)?.parent()?.join("audio"))
}

/// The folder a synced file `name` is kept in: `audio/` for a recording,
/// `assets/` for a picture; `None` for no file name.
pub fn dir_for(conn: &Connection, name: &str) -> Option<PathBuf> {
    valid_file_name(name).ok()?;
    if is_recording(ext_of(name)) { audio_dir(conn) } else { assets_dir(conn) }
}

/// `name`'s path in its folder (`dir_for`), checked as `path_in` checks;
/// a File block's (`files/<name>`), in `assets/files/` as
/// `files::path_in` finds it (a plain file there, or `None`).
pub fn file_in(conn: &Connection, name: &str) -> Option<PathBuf> {
    if let Some(bare) = crate::files::from_wire(name) {
        return crate::files::path_in(&assets_dir(conn)?, bare);
    }
    checked_in(&dir_for(conn, name)?, name, valid_file_name)
}

/// `name` inside `dir`, checked as `path_in` checks, by `valid_file_name`
/// (a picture's or a recording's name).
pub fn file_path_in(dir: &Path, name: &str) -> Option<PathBuf> {
    checked_in(dir, name, valid_file_name)
}

/// `name` inside `dir`, checked by `valid_name` and resolved: `None` if it
/// isn't valid, would end up outside `dir` (through a link, say), or is a
/// link to nothing.
pub fn path_in(dir: &Path, name: &str) -> Option<PathBuf> {
    checked_in(dir, name, valid_name)
}

fn checked_in(dir: &Path, name: &str, valid: fn(&str) -> Result<(), String>) -> Option<PathBuf> {
    valid(name).ok()?;
    let p = dir.join(name);
    if p.parent() != Some(dir) || p.file_name().and_then(|f| f.to_str()) != Some(name) {
        return None;
    }
    if let (Ok(real_dir), Ok(real)) = (dir.canonicalize(), p.canonicalize())
        && real.parent() != Some(real_dir.as_path())
    {
        return None;
    }
    // A link that leads nowhere (yet): writing to it would make its
    // target, wherever that is.
    if p.canonicalize().is_err() && std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
        return None;
    }
    Some(p)
}

/// The table, and on first creation the files already in the folder:
/// hashed, with `have = 1` and `pushed = 1` (the Mac is the hub), then a
/// `have = 0` row for every picture a note refers to that isn't there.
pub fn schema(conn: &Connection) -> rusqlite::Result<()> {
    let existed: bool =
        conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'assets'", [], |_| Ok(true)).optional()?.unwrap_or(false);
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS assets (
            name TEXT PRIMARY KEY,
            sha256 TEXT,
            size INTEGER,
            mime TEXT,
            created_at INTEGER NOT NULL DEFAULT 0,
            have INTEGER NOT NULL DEFAULT 0,
            pushed INTEGER NOT NULL DEFAULT 1
        );
        -- The hub's refusals of a picture's current bytes (its hash): this
        -- device's own, never synced (`refusals`).
        CREATE TABLE IF NOT EXISTS asset_refusals (
            name TEXT PRIMARY KEY,
            sha256 TEXT NOT NULL,
            count INTEGER NOT NULL
        );",
    )?;
    if existed {
        return crate::in_tx(conn, || scan_audio(conn));
    }
    crate::in_tx(conn, || {
        if let Some(dir) = assets_dir(conn)
            && let Ok(entries) = std::fs::read_dir(&dir)
        {
            let mut hashed = 0;
            for e in entries.flatten() {
                let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
                if !e.file_type().is_ok_and(|t| t.is_file()) || valid_name(&name).is_err() {
                    continue;
                }
                let Ok(bytes) = std::fs::read(e.path()) else { continue };
                insert(conn, &name, Some(&bytes), true, true)?;
                hashed += 1;
            }
            if hashed > 0 {
                eprintln!("learning-skills: hashed {hashed} pictures in {}", dir.display());
            }
        }
        scan_audio(conn)?;
        let mut stmt = conn.prepare("SELECT attrs_json FROM blocks WHERE kind = 'Image'")?;
        let srcs: Vec<String> = stmt
            .query_map([], |r| r.get::<_, Option<String>>(0))?
            .filter_map(|a| a.ok().flatten())
            .filter_map(|a| serde_json::from_str::<serde_json::Value>(&a).ok()?.get("src")?.as_str().map(str::to_string))
            .collect();
        for src in srcs {
            if local_name(&src) {
                insert(conn, &src, None, false, true)?;
            }
        }
        Ok(())
    })
}

/// The meta key set once the recordings in `audio/` were found.
pub(crate) const AUDIO_SCANNED: &str = "assets.audio_scanned";

/// Once per library: the recordings already in `audio/` (made before they
/// synced) get rows, hashed, `have` and `pushed`, as the pictures already
/// there did when the table came. Only real recordings within the cap
/// (`check_m4a`, `MAX_RECORDING_BYTES`): a hub would refuse the rest, so
/// they're never offered. `pushed = 1` assumes this device made them as
/// the hub, which holds for the Mac only; a phone's or Neovim's library
/// has no `audio/` before they can record (ios-recording.md C).
fn scan_audio(conn: &Connection) -> rusqlite::Result<()> {
    if crate::read_meta_in(conn, AUDIO_SCANNED).is_some() {
        return Ok(());
    }
    if let Some(dir) = audio_dir(conn)
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for e in entries.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            if !e.file_type().is_ok_and(|t| t.is_file()) || !is_recording(ext_of(&name)) || valid_file_name(&name).is_err() {
                continue;
            }
            // Its size first, so one over the cap is never read whole.
            if e.metadata().map_or(true, |m| m.len() > MAX_RECORDING_BYTES) {
                continue;
            }
            // Read through, never held: only its small boxes, then its hash.
            let checked = std::fs::File::open(e.path()).map_err(|_| crate::audio::NotAudio).and_then(|mut f| crate::audio::check_m4a_file(&mut f));
            if checked.is_err() {
                continue;
            }
            let Ok(hashed) = sha256_file(&e.path()) else { continue };
            insert_hashed(conn, &name, Some(hashed), true, true)?;
        }
    }
    crate::write_meta_in(conn, AUDIO_SCANNED, "1")
}

/// A picture `src` that names a file in the assets folder (not a web
/// picture or an absolute path).
fn local_name(src: &str) -> bool {
    valid_name(src).is_ok()
}

/// A row for `name` if it has none: with `bytes` hashed when given.
fn insert(conn: &Connection, name: &str, bytes: Option<&[u8]>, have: bool, pushed: bool) -> rusqlite::Result<()> {
    insert_hashed(conn, name, bytes.map(|b| (sha256_hex(b), b.len() as u64)), have, pushed)
}

/// `insert` with the hash and size already known (`sha256_file`).
fn insert_hashed(conn: &Connection, name: &str, hashed: Option<(String, u64)>, have: bool, pushed: bool) -> rusqlite::Result<()> {
    let (sha, size) = hashed.map_or((None, None), |(s, n)| (Some(s), Some(n as i64)));
    conn.execute(
        "INSERT OR IGNORE INTO assets(name, sha256, size, mime, created_at, have, pushed) VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![name, sha, size, mime(ext_of(name)), crate::now(), have, pushed],
    )?;
    Ok(())
}

/// The local file names `blocks` refer to: pictures (not web pictures or
/// absolute paths) and recordings, children included, each once.
pub fn refs(blocks: &[Block]) -> Vec<String> {
    fn walk(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            let name = match &b.kind {
                BlockKind::Image { src, .. } if local_name(src) => Some(src.as_str()),
                // A recording's file: its bare name, or an old path's.
                BlockKind::Audio { src, .. } => crate::audio::file_name(src).filter(|n| valid_file_name(n).is_ok()),
                _ => None,
            };
            if let Some(name) = name
                && !out.iter().any(|o| o == name)
            {
                out.push(name.to_string());
            }
            walk(&b.children, out);
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out);
    out
}

/// After a note is saved or a sync change applied: a row for every
/// picture its blocks refer to that has none (`have = 1` and hashed when
/// the file is here, else `have = 0`). Existing rows are left as they are.
/// File blocks' files too (`files/<name>`): their rows are only sent and
/// fetched with a hub that takes them (`sync::files`, `"files": 1`).
pub fn note_refs(conn: &Connection, blocks: &[Block]) -> rusqlite::Result<()> {
    for name in refs(blocks).into_iter().chain(crate::files::refs(blocks)) {
        if get(conn, &name)?.is_some() {
            continue;
        }
        let hashed = file_in(conn, &name).filter(|p| p.is_file()).and_then(|p| sha256_file(&p).ok());
        let have = hashed.is_some();
        insert_hashed(conn, &name, hashed, have, true)?;
    }
    Ok(())
}

/// A picture added on this device (the phone's camera or library):
/// checked and stored like any, with a row `have = 1, pushed = 0`. The
/// same picture (by hash) already here is not stored again: its name.
pub fn add(conn: &Connection, bytes: &[u8], ext: &str, name: Option<&str>) -> Result<String, ImageError> {
    let dir = assets_dir(conn).ok_or_else(|| ImageError::Unreadable("no assets folder".into()))?;
    let sql = |e: rusqlite::Error| ImageError::Unreadable(e.to_string());
    // Checked first, as any picture is, the same bytes under another
    // extension included.
    let ext_l = ext.to_ascii_lowercase();
    if !EXTS.contains(&ext_l.as_str()) {
        return Err(ImageError::Format(ext_l));
    }
    if bytes.len() as u64 > max_bytes(&ext_l) {
        return Err(ImageError::TooBig(bytes.len() as u64, max_bytes(&ext_l)));
    }
    check_picture_as(bytes, &ext_l)?;
    let sha = sha256_hex(bytes);
    let same: Vec<String> = conn
        .prepare("SELECT name FROM assets WHERE sha256 = ? AND have = 1")
        .map_err(sql)?
        .query_map(params![sha], |r| r.get(0))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    if let Some(n) = same.into_iter().find(|n| path_in(&dir, n).is_some_and(|p| p.is_file())) {
        return Ok(n);
    }
    let file = store_image_in(&dir, bytes, ext, name)?;
    conn.execute(
        "INSERT OR REPLACE INTO assets(name, sha256, size, mime, created_at, have, pushed) VALUES (?, ?, ?, ?, ?, 1, 0)",
        params![file, sha, bytes.len() as i64, mime(ext_of(&file)), crate::now()],
    )
    .map_err(sql)?;
    Ok(file)
}

/// A picture this device wrote into the assets folder itself (a pack's
/// import): a row `have = 1, pushed = 0`, so it goes to the hub. Call it
/// before the note that shows it is saved, whose pass (`note_refs`) would
/// take the file for one that came from the hub. A row that's already
/// there is left as it is.
pub fn record_added(conn: &Connection, name: &str) -> Result<(), ImageError> {
    let path = file_in(conn, name).ok_or_else(|| ImageError::Unreadable(format!("not a file name here: {name:?}")))?;
    let hashed = sha256_file(&path).map_err(|e| ImageError::Unreadable(e.to_string()))?;
    insert_hashed(conn, name, Some(hashed), true, false).map_err(|e| ImageError::Unreadable(e.to_string()))
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub sha256: Option<String>,
    pub size: Option<i64>,
    pub have: bool,
    pub pushed: bool,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Asset> {
    Ok(Asset { name: r.get(0)?, sha256: r.get(1)?, size: r.get(2)?, have: r.get(3)?, pushed: r.get(4)? })
}

const COLS: &str = "name, sha256, size, have, pushed";

pub fn get(conn: &Connection, name: &str) -> rusqlite::Result<Option<Asset>> {
    conn.query_row(&format!("SELECT {COLS} FROM assets WHERE name = ?"), params![name], row).optional()
}

/// Pictures made here the hub doesn't have yet, oldest first.
pub fn to_push(conn: &Connection) -> rusqlite::Result<Vec<Asset>> {
    conn.prepare(&format!("SELECT {COLS} FROM assets WHERE have = 1 AND pushed = 0 ORDER BY rowid"))?.query_map([], row)?.collect()
}

/// Pictures notes refer to that aren't here yet.
pub fn missing(conn: &Connection) -> rusqlite::Result<Vec<Asset>> {
    conn.prepare(&format!("SELECT {COLS} FROM assets WHERE have = 0 ORDER BY rowid"))?.query_map([], row)?.collect()
}

pub fn mark_pushed(conn: &Connection, name: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE assets SET pushed = 1 WHERE name = ?", params![name])?;
    conn.execute("DELETE FROM asset_refusals WHERE name = ?", params![name])?;
    Ok(())
}

/// A picture not yet on the hub (`pushed = 0`) is now these bytes: its
/// hash and size recorded, in place (its row and place in the queue
/// kept). One already on the hub is never changed.
pub fn record_bytes(conn: &Connection, name: &str, sha256: &str, size: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE assets SET sha256 = ?, size = ? WHERE name = ? AND pushed = 0", params![sha256, size, name])?;
    Ok(())
}

/// How often the hub refused picture `name` with these bytes (`sha256`,
/// of the file as it is now): 0 when it never did, or did other bytes.
pub fn refusals(conn: &Connection, name: &str, sha256: &str) -> rusqlite::Result<u32> {
    Ok(conn
        .query_row("SELECT count FROM asset_refusals WHERE name = ? AND sha256 = ?", params![name, sha256], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

/// One more refusal of `name` with these bytes; other bytes start again
/// from one. The count now.
pub fn note_refusal(conn: &Connection, name: &str, sha256: &str) -> rusqlite::Result<u32> {
    conn.execute(
        "INSERT INTO asset_refusals(name, sha256, count) VALUES (?1, ?2, 1)
         ON CONFLICT(name) DO UPDATE SET count = CASE WHEN sha256 = excluded.sha256 THEN count + 1 ELSE 1 END, sha256 = excluded.sha256",
        params![name, sha256],
    )?;
    refusals(conn, name, sha256)
}

/// The file for `name` arrived (its hash checked): `have = 1`.
/// Re-inserted rather than updated, so it gets a new rowid: the hub's
/// list (`since`, by rowid) shows it to phones that already listed past
/// its old row.
pub fn mark_have(conn: &Connection, name: &str, sha256: &str, size: i64) -> rusqlite::Result<()> {
    let created: Option<i64> = conn.query_row("SELECT created_at FROM assets WHERE name = ?", params![name], |r| r.get(0)).optional()?;
    // Written again (a new rowid: `list_since` hands it out anew), in one
    // transaction: a full disk at the insert keeps the row as it was.
    crate::in_tx(conn, || {
        conn.execute("DELETE FROM assets WHERE name = ?", params![name])?;
        conn.execute(
            "INSERT INTO assets(name, sha256, size, mime, created_at, have, pushed) VALUES (?, ?, ?, ?, ?, 1, 1)",
            params![name, sha256, size, mime(ext_of(name)), created.unwrap_or_else(crate::now)],
        )?;
        Ok(())
    })
}

/// The pictures this device has, after `since` (a rowid; 0 for all), at
/// most `limit`: (rowid, asset).
pub fn list_since(conn: &Connection, since: i64, limit: usize) -> rusqlite::Result<Vec<(i64, Asset)>> {
    conn.prepare(&format!("SELECT rowid, {COLS} FROM assets WHERE have = 1 AND rowid > ? ORDER BY rowid LIMIT ?"))?
        .query_map(params![since, limit as i64], |r| {
            Ok((r.get(0)?, Asset { name: r.get(1)?, sha256: r.get(2)?, size: r.get(3)?, have: r.get(4)?, pushed: r.get(5)? }))
        })?
        .collect()
}

/// Pictures notes refer to that aren't here yet, and pictures made here
/// the hub doesn't have yet.
pub fn status(conn: &Connection) -> rusqlite::Result<(u32, u32)> {
    conn.query_row("SELECT coalesce(sum(have = 0), 0), coalesce(sum(have = 1 AND pushed = 0), 0) FROM assets", [], |r| Ok((r.get(0)?, r.get(1)?)))
}

#[cfg(test)]
mod tests;
