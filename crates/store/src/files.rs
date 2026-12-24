//! File blocks' files (vault-attachments.md, "Decided"): PDFs, video,
//! recordings and text kept in `assets/files/`, opened in the Mac's own
//! apps. What's safe to open is decided here, by the file's content and
//! not only its name:
//!
//! - the name is one plain component inside `assets/files/`, checked
//!   again each time it's opened (a link there can't lead out);
//! - an allow-list of kinds, each checked by its first bytes: a PDF, a
//!   picture, MP4/MOV/M4A, Ogg (opus), plain UTF-8 text;
//! - text-like code (txt, lua) opens in the text editor, explicitly,
//!   never through its default handler, so nothing is ever run;
//! - anything else, or content that doesn't match its name: Show in
//!   Finder only. Nothing here changes a file's mode or quarantine.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The folder in `assets/`.
pub const DIR: &str = "files";

/// The longest name, in bytes.
pub const MAX_NAME: usize = 200;

/// The kinds a File block's file may be, by its extension.
const ALLOWED: &[&str] = &["pdf", "mp4", "mov", "m4a", "opus", "txt", "lua", "md", "png", "jpg", "jpeg", "gif", "webp"];

/// What the file's first bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Pdf,
    /// ISO media: MP4, MOV, M4A.
    Media,
    Ogg,
    Picture,
    Text,
    Other,
}

/// What a click on the row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// The Mac's default app for it (Preview for a PDF, QuickTime for a
    /// film).
    Default(PathBuf),
    /// The text editor, by name: never the file's default handler.
    TextEditor(PathBuf),
    /// Only Show in Finder: not a kind the app opens, or its content
    /// isn't what its name says.
    FinderOnly(PathBuf),
    /// Not there, or not a plain file inside `assets/files/`: why.
    Refused(&'static str),
}

/// A row's icon and kind word, by the extension.
pub fn kind_word(name: &str) -> &'static str {
    match ext(name).as_str() {
        "pdf" => "PDF",
        "mp4" | "mov" => "Video",
        "m4a" | "opus" => "Audio",
        "txt" | "md" => "Text",
        "lua" => "Code",
        "png" | "jpg" | "jpeg" | "gif" | "webp" => "Picture",
        _ => "File",
    }
}

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// A File block's name, from a note (synced, pasted, typed): one plain
/// file name, no folders, no leading dot, no control characters.
pub fn valid_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.len() > MAX_NAME {
        return Err("a name of 1 to 200 bytes");
    }
    if name.starts_with('.') || name == ".." {
        return Err("no leading dot");
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control()) {
        return Err("one plain file name");
    }
    Ok(())
}

/// `name` in `assets/files/`, resolved: `None` if it isn't valid, isn't a
/// plain file, or resolves outside the folder.
pub fn path_in(assets: &Path, name: &str) -> Option<PathBuf> {
    valid_name(name).ok()?;
    let dir = assets.join(DIR);
    let p = dir.join(name);
    let meta = std::fs::symlink_metadata(&p).ok()?;
    if !meta.is_file() {
        return None;
    }
    let real_dir = dir.canonicalize().ok()?;
    let real = p.canonicalize().ok()?;
    (real.parent() == Some(real_dir.as_path())).then_some(real)
}

/// What the first bytes of a file say it is.
pub fn sniff(head: &[u8]) -> Content {
    if head.starts_with(b"%PDF-") {
        Content::Pdf
    } else if head.len() >= 12 && &head[4..8] == b"ftyp" {
        Content::Media
    } else if head.starts_with(b"OggS") {
        Content::Ogg
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") || head.starts_with(&[0xFF, 0xD8, 0xFF]) || head.starts_with(b"GIF8") || (head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP") {
        Content::Picture
    } else if !head.contains(&0) && text_prefix(head) {
        Content::Text
    } else {
        Content::Other
    }
}

/// `head` is UTF-8, allowing a character cut off at its end.
fn text_prefix(head: &[u8]) -> bool {
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && head.len() - e.valid_up_to() < 4,
    }
}

/// Whether content `c` is what extension `e` says.
fn agrees(e: &str, c: Content) -> bool {
    match e {
        "pdf" => c == Content::Pdf,
        "mp4" | "mov" | "m4a" => c == Content::Media,
        "opus" => c == Content::Ogg,
        "png" | "jpg" | "jpeg" | "gif" | "webp" => c == Content::Picture,
        "txt" | "lua" | "md" => c == Content::Text,
        _ => false,
    }
}

/// What opening File block file `name` does, checked now (as it's
/// clicked): its name, its place, its kind and its content.
pub fn open(assets: &Path, name: &str) -> Open {
    if valid_name(name).is_err() {
        return Open::Refused("not a plain file name");
    }
    let Some(path) = path_in(assets, name) else { return Open::Refused("not in the library's files") };
    let mut head = [0u8; 4096];
    let n = std::fs::File::open(&path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let e = ext(name);
    if !ALLOWED.contains(&e.as_str()) || !agrees(&e, sniff(&head[..n])) {
        return Open::FinderOnly(path);
    }
    match e.as_str() {
        "txt" | "lua" | "md" => Open::TextEditor(path),
        // Nothing on the Mac plays Ogg Opus: the Finder, where he can
        // choose an app.
        "opus" => Open::FinderOnly(path),
        _ => Open::Default(path),
    }
}

/// The size to show: "1.2 MB", "340 KB", "12 bytes".
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.),
        b if b >= 1024 => format!("{} KB", b.div_ceil(1024)),
        1 => "1 byte".into(),
        b => format!("{b} bytes"),
    }
}

// ---- file sync (file-sync.md) ----
//
// A File block's file travels as `files/<bare name>`, the bare name being
// `<first 8 hex of its SHA-256>-<stem>.<ext>`. Every boundary that takes
// one in (the Mac's hub, the server, a device's download) checks it with
// `check_upload`; `add` makes only names that pass it.

/// The largest file, in bytes.
pub const MAX_BYTES: usize = 50 * 1024 * 1024;

/// How a File block's file is named on the wire and in the `assets` table.
pub const WIRE_PREFIX: &str = "files/";

/// Pushes of a larger file wait for Wi-Fi (the owner: "over 5 MB on
/// Wi-Fi only"). Downloads are on Wi-Fi only, as pictures'.
pub const WIFI_ONLY_OVER: u64 = 5 * 1024 * 1024;

/// The bare name of a wire name, or `None` if it isn't a file's.
pub fn from_wire(name: &str) -> Option<&str> {
    name.strip_prefix(WIRE_PREFIX).filter(|n| !n.is_empty())
}

/// Whether `bytes` may come in under bare name `name`: a plain name, an
/// allowed kind, at most `MAX_BYTES`, content that is what the extension
/// says, and the name starting with its own hash, so no other bytes can
/// arrive under a file's name.
pub fn check_upload(name: &str, bytes: &[u8]) -> Result<(), &'static str> {
    valid_name(name)?;
    if !ALLOWED.contains(&ext(name).as_str()) {
        return Err("not a kind of file the library keeps");
    }
    if bytes.len() > MAX_BYTES {
        return Err("larger than 50 MB");
    }
    if !agrees(&ext(name), sniff(&bytes[..bytes.len().min(4096)])) {
        return Err("its content isn't what its name says");
    }
    let hash = crate::assets::sha256_hex(bytes);
    if name.as_bytes().get(..9) != Some(format!("{}-", &hash[..8]).as_bytes()) {
        return Err("its name doesn't start with its own hash");
    }
    Ok(())
}

/// `check_upload`, for a file on disk that `sha256` (hex) is the hash of
/// (a download, before it gets its name): its size and first bytes read,
/// never the whole of it.
pub fn check_file(name: &str, path: &Path, sha256: &str) -> Result<(), &'static str> {
    valid_name(name)?;
    if !ALLOWED.contains(&ext(name).as_str()) {
        return Err("not a kind of file the library keeps");
    }
    let mut f = std::fs::File::open(path).map_err(|_| "unreadable")?;
    if f.metadata().map_err(|_| "unreadable")?.len() > MAX_BYTES as u64 {
        return Err("larger than 50 MB");
    }
    let mut head = [0u8; 4096];
    let mut n = 0;
    while n < head.len() {
        match f.read(&mut head[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return Err("unreadable"),
        }
    }
    if !agrees(&ext(name), sniff(&head[..n])) {
        return Err("its content isn't what its name says");
    }
    if sha256.len() < 8 || name.as_bytes().get(..9) != Some(format!("{}-", sha256[..8].to_ascii_lowercase()).as_bytes()) {
        return Err("its name doesn't start with its own hash");
    }
    Ok(())
}

/// File `name` (bare) is on this device: its row says it came (or was
/// made here), and a plain file is in its place.
pub fn arrived(conn: &rusqlite::Connection, name: &str) -> bool {
    let have = conn
        .query_row("SELECT have FROM assets WHERE name = ?", [format!("{WIRE_PREFIX}{name}")], |r| r.get::<_, bool>(0))
        .unwrap_or(false);
    have && crate::assets::assets_dir(conn).is_some_and(|a| path_in(&a, name).is_some())
}

/// Where a new file `name` goes: in `assets/files/`, made if it's
/// missing. `None` for a name that isn't plain, when `files` is a link or
/// not a folder, or when something other than a plain file has the name.
/// The caller writes `<place>.part` and renames it.
pub fn dest_in(assets: &Path, name: &str) -> Option<PathBuf> {
    valid_name(name).ok()?;
    let dir = assets.join(DIR);
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => return None,
        Ok(_) => {}
        Err(_) => {
            if std::fs::symlink_metadata(assets).is_ok_and(|m| m.file_type().is_symlink()) {
                return None;
            }
            std::fs::create_dir_all(&dir).ok()?;
        }
    }
    let p = dir.canonicalize().ok()?.join(name);
    match std::fs::symlink_metadata(&p) {
        Ok(m) if !m.is_file() => None,
        _ => Some(p),
    }
}

/// A file added on this device (the Mac's importer): checked, stored in
/// `assets/files/` under its hash-led name, and a row `files/<name>` with
/// `have = 1, pushed = 0`, so it goes to the hub. The same bytes under the
/// same name already there: that name, nothing written. Its bare name.
pub fn add(conn: &rusqlite::Connection, bytes: &[u8], original: &str) -> Result<String, String> {
    let assets = crate::assets::assets_dir(conn).ok_or("no assets folder")?;
    let (stem, e) = original.rsplit_once('.').unwrap_or((original, ""));
    let e = e.to_ascii_lowercase();
    let stem = crate::assets::clean_name(stem);
    let stem = if stem.is_empty() { "file".to_string() } else { stem };
    let hash = crate::assets::sha256_hex(bytes);
    let name = format!("{}-{stem}.{e}", &hash[..8]);
    check_upload(&name, bytes)?;
    let dest = dest_in(&assets, &name).ok_or("no place for it in the library's files")?;
    let here = std::fs::read(&dest).ok();
    match here {
        Some(h) if h == bytes => {}
        Some(_) => return Err("another file has its name".into()),
        None => {
            let part = dest.with_file_name(format!("{name}.part"));
            std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
            std::fs::rename(&part, &dest).map_err(|e| {
                let _ = std::fs::remove_file(&part);
                e.to_string()
            })?;
        }
    }
    conn.execute(
        "INSERT OR IGNORE INTO assets(name, sha256, size, mime, created_at, have, pushed) VALUES (?, ?, ?, 'application/octet-stream', ?, 1, 0)",
        rusqlite::params![format!("{WIRE_PREFIX}{name}"), hash, bytes.len() as i64, crate::now()],
    )
    .map_err(|e| e.to_string())?;
    Ok(name)
}

/// The files `blocks` refer to, on the wire (`files/<path>`), children
/// included, each once; a path that isn't a plain name is left out.
pub fn refs(blocks: &[learning_skills_core::block::Block]) -> Vec<String> {
    fn walk(blocks: &[learning_skills_core::block::Block], out: &mut Vec<String>) {
        for b in blocks {
            if let learning_skills_core::block::BlockKind::File { path, .. } = &b.kind
                && valid_name(path).is_ok()
            {
                let wire = format!("{WIRE_PREFIX}{path}");
                if !out.contains(&wire) {
                    out.push(wire);
                }
            }
            walk(&b.children, out);
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut out);
    out
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
