//! The pictures' part of a round, after the notes.
//!
//! - Push: each picture made here (`pushed = 0`) is uploaded with its
//!   SHA-256, then marked pushed. A cut-off upload fails the hub's hash
//!   check and stays `pushed = 0` for the next round.
//! - Pull (only when `FileOptions::pull`, i.e. on Wi-Fi): the pictures
//!   notes name that aren't here (`have = 0`), the ones in `first` (the
//!   open note's) before the rest, at most `max_requests` per round. Each
//!   is checked against the hash the hub sends (and the one recorded, if
//!   any) before it's written, under a hidden name and then renamed, so a
//!   half-written file never has a picture's name.
//! - An SVG comes down as is (checked), plus drawn as a PNG
//!   `svg_width` wide next to it (`<name>.png`), which is what the phone
//!   shows. An SVG that never came down (made here, or a pack's) gets
//!   its drawing after the downloads, on Wi-Fi too.
//! - One the hub hasn't got yet goes to the back of the queue, and so
//!   does an upload the hub refused. With pictures to come down, uploads
//!   take at most half a round's requests.
//! - An upload refused for what it is (not a picture, too big) is said
//!   once, and tried `GIVE_UP_AFTER` times for the same bytes (counted in
//!   this device's `asset_refusals`), then left alone until they change.
//!
//! - File blocks' files (`files/<name>`, file-sync.md) go after the
//!   pictures, only to and from a hub that takes them (its hello says
//!   `"files": 1`): read and sent from their file, never held whole, a
//!   push over 5 MB on Wi-Fi only, downloads (on Wi-Fi) checked as the
//!   hub checks an upload before they get their name. With a hub that
//!   doesn't take them they wait, and the report says so once.
//!
//! Nothing is ever deleted or overwritten.

use crate::{SyncError, Transport, TransportError};
use learning_skills_store::assets::{self, Asset};
use learning_skills_store::files;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FileOptions {
    /// Download missing pictures (on Wi-Fi). Uploads happen either way.
    pub pull: bool,
    /// How wide SVGs are drawn for this device (twice the screen width).
    pub svg_width: u32,
    /// Names to fetch before the rest (the open note's pictures).
    pub first: Vec<String>,
    /// Uploads and downloads in one round, at most (a few at a time; the
    /// next round goes on).
    pub max_requests: usize,
    /// The hub takes recordings (its hello says so: owner, 2026-12-22).
    /// Off, recordings neither go up nor come down, and wait; they're
    /// never counted as failed.
    pub recordings: bool,
    /// The hub takes File blocks' files (`"files": 1`). Off, they neither
    /// go up nor come down, and wait (`FileReport::files_wait`).
    pub files: bool,
    /// How a downloaded picture's bytes are written (`std::fs::write`).
    /// Tests make it fail as a full disk does.
    #[doc(hidden)]
    pub write_file: fn(&Path, &[u8]) -> std::io::Result<()>,
    /// How a recording's download is written, a part at a time as it
    /// comes (`write_all`; tests make it fail).
    pub write_part: fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
}

fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

fn write_part(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    file.write_all(bytes)
}

impl Default for FileOptions {
    fn default() -> Self {
        FileOptions { pull: true, svg_width: 1600, first: Vec::new(), max_requests: 24, recordings: false, files: false, write_file, write_part }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileReport {
    pub pushed: usize,
    /// The pictures `pushed` counts: their names.
    pub uploaded: Vec<String>,
    /// Pictures that arrived (or were found here) this round: their names.
    pub ready: Vec<String>,
    /// Pictures that failed (a bad hash, refused by the hub), and why.
    pub failed: Vec<(String, PictureProblem)>,
    /// Why the pictures stopped before the end (offline, busy).
    pub stopped: Option<TransportError>,
    /// A picture couldn't be written here for lack of space: the
    /// pictures stopped for this round (the rest wait, nothing marked).
    pub disk_full: bool,
    /// Files wait to go up or come down, and the hub doesn't take them
    /// yet: `FILES_WAIT` is the line to show.
    pub files_wait: bool,
}

/// What the status line says while `FileReport::files_wait`.
pub const FILES_WAIT: &str = "Files wait for the Mac to be updated";

/// A File block's file waits to go up or come down: only then is the hub
/// asked whether it takes them (`Transport::takes_files`).
pub fn files_waiting(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(assets::to_push(conn)?.iter().chain(&assets::missing(conn)?).any(|a| is_file(&a.name)))
}

/// `name` is a File block's file's (`files/<name>`).
fn is_file(name: &str) -> bool {
    files::from_wire(name).is_some()
}

/// A recording waits to go up or come down: only then is the hub asked
/// whether it takes them (`Transport::takes_recordings`).
pub fn recordings_waiting(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(assets::to_push(conn)?.iter().chain(&assets::missing(conn)?).any(|a| is_recording(&a.name)))
}

/// `name` is a recording's (`.m4a`), which goes to `audio/`.
fn is_recording(name: &str) -> bool {
    assets::is_recording(name.rsplit_once('.').map_or("", |(_, e)| e))
}

/// The rendered PNG the phone shows for an SVG: next to it.
pub fn svg_png_name(name: &str) -> String {
    format!("{name}.png")
}

/// How a hub client says the hub refused a picture as not a picture
/// (`400 not_a_picture`), or as other bytes than their hash (`400
/// bad_hash`): told apart by the hub's `error`, never by its words.
pub const REFUSED_NOT_A_PICTURE: &str = "the hub found this file isn't a picture";
pub const REFUSED_CHANGED: &str = "the hub got other bytes than their hash (cut off?)";

/// Why a picture couldn't sync. Each app says it in its own words; the
/// hub's own text is kept only in `Other`, for the log.
#[derive(Clone, Debug, PartialEq)]
pub enum PictureProblem {
    /// Refused as too big: the file's size and the hub's limit, in bytes.
    TooBig { size: u64, limit: u64 },
    NotAPicture,
    /// The hub refused a recording as not one it takes.
    NotARecording,
    /// The hub got other bytes than their hash: cut off, or changed.
    Changed,
    /// The file here isn't the one recorded and isn't a picture (damaged
    /// on disk, half written): not sent, so the damage stays here.
    Damaged,
    /// A download that failed for its own reason (a bad hash, not a
    /// picture, refused); the reason, for the log.
    NotDownloaded(String),
    Other(String),
}

impl std::fmt::Display for PictureProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PictureProblem::TooBig { size, limit } => write!(f, "too big: {size} bytes, the limit is {limit}"),
            PictureProblem::NotAPicture => write!(f, "{REFUSED_NOT_A_PICTURE}"),
            PictureProblem::NotARecording => write!(f, "the hub found this file isn't a recording"),
            PictureProblem::Changed => write!(f, "{REFUSED_CHANGED}"),
            PictureProblem::Damaged => write!(f, "the file here changed and isn't a picture (damaged?)"),
            PictureProblem::NotDownloaded(m) | PictureProblem::Other(m) => write!(f, "{m}"),
        }
    }
}

/// An upload's refusal, as a problem: the size from the file, the limit
/// from the hub's "at most N bytes" (else this device's, the same).
fn refused(e: &TransportError, name: &str, size: usize) -> PictureProblem {
    match e {
        TransportError::TooBig(m) => {
            let said = m.strip_prefix("at most ").and_then(|r| r.strip_suffix(" bytes")).and_then(|n| n.trim().parse().ok());
            let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
            PictureProblem::TooBig { size: size as u64, limit: said.unwrap_or_else(|| assets::max_bytes(ext)) }
        }
        TransportError::Permanent(m) if m == REFUSED_NOT_A_PICTURE && is_recording(name) => PictureProblem::NotARecording,
        TransportError::Permanent(m) if m == REFUSED_NOT_A_PICTURE => PictureProblem::NotAPicture,
        TransportError::Permanent(m) if m == REFUSED_CHANGED => PictureProblem::Changed,
        other => PictureProblem::Other(match other {
            TransportError::Permanent(m) => m.clone(),
            e => e.to_string(),
        }),
    }
}

/// Refusals of the same bytes (not a picture, too big) before an upload
/// is left alone; new bytes are tried again from zero.
pub const GIVE_UP_AFTER: u32 = 3;

pub fn sync_files(conn: &Connection, t: &dyn Transport, o: &FileOptions) -> Result<FileReport, SyncError> {
    let mut r = FileReport::default();
    let Some(dir) = assets::assets_dir(conn) else { return Ok(r) };
    for d in [Some(dir.clone()), assets::audio_dir(conn), Some(dir.join(files::DIR))].into_iter().flatten() {
        remove_cut_off_downloads(&d);
    }
    let mut budget = o.max_requests;
    // Recordings and files only to and from a hub that takes them.
    let taken = |name: &str| (o.recordings || !is_recording(name)) && (o.files || !is_file(name));
    r.files_wait = !o.files && files_waiting(conn)?;
    // Pictures before files, each oldest first.
    let up_first = |list: Vec<Asset>| -> Vec<Asset> {
        let (f, mut p): (Vec<Asset>, Vec<Asset>) = list.into_iter().partition(|a| is_file(&a.name));
        p.extend(f);
        p
    };
    // Up. With pictures to come down, at most half the round: uploads the
    // hub keeps refusing can't keep the downloads from ever happening.
    let downloads = o.pull && assets::missing(conn)?.iter().any(|a| taken(&a.name));
    let mut up = if downloads { budget.div_ceil(2) } else { budget };
    for a in up_first(assets::to_push(conn)?) {
        if up == 0 {
            break;
        }
        if !taken(&a.name) {
            continue;
        }
        let path = assets::file_in(conn, &a.name);
        // A long recording, or a file over 5 MB, waits for Wi-Fi (its
        // size read first, so it's not read whole on mobile data).
        let wifi_over = if is_file(&a.name) { files::WIFI_ONLY_OVER } else { assets::WIFI_ONLY_OVER };
        if (is_recording(&a.name) || is_file(&a.name))
            && !o.pull
            && path.as_ref().and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() > wifi_over)
        {
            continue;
        }
        // A picture (at most 20 MiB) is read whole; a recording (up to
        // 200 MiB) or a file (50 MB) never is: hashed through, then sent
        // from its file.
        let here = path.filter(|p| p.is_file()).and_then(|p| {
            if is_recording(&a.name) || is_file(&a.name) {
                let (sha, size) = assets::sha256_file(&p).ok()?;
                Some((p, None, sha, size))
            } else {
                let bytes = std::fs::read(&p).ok()?;
                let (sha, size) = (assets::sha256_hex(&bytes), bytes.len() as u64);
                Some((p, Some(bytes), sha, size))
            }
        });
        let Some((path, bytes, now, size)) = here else {
            r.failed.push((a.name.clone(), PictureProblem::Other("the file isn't here".into())));
            continue;
        };
        // Refused for what it is (not a picture, too big) three times:
        // left alone, here and in its note, until its bytes change.
        if assets::refusals(conn, &a.name, &now)? >= GIVE_UP_AFTER {
            continue;
        }
        // Not the bytes recorded: a file replaced before it went up (the
        // same name) goes as it is now, with its own hash, once it checks
        // as a picture as an add would; one that doesn't (damaged on
        // disk, half written) isn't sent, so the damage stays here. Said
        // once and checked three times, as a refusal; the record kept.
        if a.sha256.as_deref().is_some_and(|recorded| recorded != now) {
            let ext = a.name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
            let fine = match (&bytes, files::from_wire(&a.name)) {
                (Some(b), _) => assets::check_file_as(b, &ext).is_ok(),
                (None, Some(bare)) => files::check_file(bare, &path, &now).is_ok(),
                (None, None) => std::fs::File::open(&path).is_ok_and(|mut f| learning_skills_store::audio::check_m4a_file(&mut f).is_ok()),
            };
            if !fine {
                if assets::note_refusal(conn, &a.name, &now)? == 1 {
                    r.failed.push((a.name.clone(), PictureProblem::Damaged));
                }
                requeue(conn, &a.name)?;
                continue;
            }
            assets::record_bytes(conn, &a.name, &now, size as i64)?;
        }
        let sha = now.clone();
        budget -= 1;
        up -= 1;
        let sent = match &bytes {
            Some(b) => t.put_asset(&a.name, b, &sha),
            None => t.put_file(&a.name, &path, &sha),
        };
        match sent {
            Ok(()) => {
                assets::mark_pushed(conn, &a.name)?;
                r.pushed += 1;
                r.uploaded.push(a.name.clone());
            }
            // Refused: to the back, so it can't hold up the rest. A
            // refusal of the file itself is counted, and said once per
            // version of its bytes; any other is said each time, as it
            // may pass (a cut-off upload, the hub's own trouble).
            Err(e @ (TransportError::Permanent(_) | TransportError::TooBig(_))) => {
                let problem = refused(&e, &a.name, size as usize);
                let first = match problem {
                    PictureProblem::NotAPicture | PictureProblem::NotARecording | PictureProblem::TooBig { .. } => {
                        assets::note_refusal(conn, &a.name, &now)? == 1
                    }
                    _ => true,
                };
                if first {
                    r.failed.push((a.name.clone(), problem));
                }
                requeue(conn, &a.name)?;
            }
            Err(e) => {
                r.stopped = Some(e);
                return Ok(r);
            }
        }
    }
    if !o.pull {
        return Ok(r);
    }
    // Down: the open note's first, then oldest first.
    let mut missing = assets::missing(conn)?;
    missing.retain(|a| taken(&a.name));
    missing.sort_by_key(|a| (is_file(&a.name), o.first.iter().position(|n| *n == a.name).unwrap_or(usize::MAX)));
    for a in missing {
        // Already here (made here, or copied in): just recorded.
        if let Some(p) = assets::file_in(conn, &a.name).filter(|p| p.is_file())
            && let Ok((sha, size)) = assets::sha256_file(&p)
        {
            assets::mark_have(conn, &a.name, &sha, size as i64)?;
            r.ready.push(a.name);
            continue;
        }
        if budget == 0 {
            break;
        }
        let got = if let Some(bare) = files::from_wire(&a.name) {
            fetch_file(conn, t, &dir, bare, &a, o, &mut budget)
        } else {
            let Some(into) = assets::dir_for(conn, &a.name) else { continue };
            fetch(conn, t, &into, &a, o, &mut budget)
        };
        match got {
            Ok(true) => r.ready.push(a.name),
            Ok(false) => requeue(conn, &a.name)?,
            Err(Fail::Bad(m)) => {
                r.failed.push((a.name.clone(), PictureProblem::NotDownloaded(m)));
                requeue(conn, &a.name)?;
            }
            Err(Fail::Stop(e)) => {
                r.stopped = Some(e);
                break;
            }
            Err(Fail::Full) => {
                r.disk_full = true;
                break;
            }
            Err(Fail::Store(e)) => return Err(e.into()),
        }
    }
    if r.stopped.is_some() || r.disk_full {
        return Ok(r);
    }
    // Drawings for the SVGs that are here but never came down.
    for name in undrawn(conn, &dir)? {
        if budget == 0 {
            break;
        }
        match draw(t, &dir, &name, o, &mut budget) {
            Ok(true) => r.ready.push(name),
            Ok(false) => {}
            Err(Fail::Bad(m)) => r.failed.push((name, PictureProblem::NotDownloaded(m))),
            Err(Fail::Stop(e)) => {
                r.stopped = Some(e);
                break;
            }
            Err(Fail::Full) => {
                r.disk_full = true;
                break;
            }
            Err(Fail::Store(e)) => return Err(e.into()),
        }
    }
    Ok(r)
}

enum Fail {
    /// This picture: a bad hash, not a picture, refused.
    Bad(String),
    /// All of them for now: offline, busy.
    Stop(TransportError),
    /// All of them for now: no space here to write one.
    Full,
    Store(rusqlite::Error),
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        Fail::Store(e)
    }
}

fn get(t: &dyn Transport, name: &str, width: Option<u32>, budget: &mut usize) -> Result<Option<crate::Fetched>, Fail> {
    *budget = budget.saturating_sub(1);
    match t.get_asset(name, width) {
        Ok(f) => Ok(f),
        Err(TransportError::Permanent(m) | TransportError::TooBig(m)) => Err(Fail::Bad(m)),
        Err(e) => Err(Fail::Stop(e)),
    }
}

/// Download picture `a` (and for an SVG its PNG), checked. `false`: the
/// hub hasn't got it yet.
fn fetch(conn: &Connection, t: &dyn Transport, dir: &Path, a: &Asset, o: &FileOptions, budget: &mut usize) -> Result<bool, Fail> {
    if is_recording(&a.name) {
        return fetch_recording(conn, t, dir, a, o, budget);
    }
    let Some(f) = get(t, &a.name, None, budget)? else { return Ok(false) };
    let sha = assets::sha256_hex(&f.bytes);
    if sha != f.sha256.to_ascii_lowercase() || a.sha256.as_ref().is_some_and(|known| *known != sha) {
        return Err(Fail::Bad(format!("the hash doesn't match ({} bytes came)", f.bytes.len())));
    }
    let ext = a.name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    assets::check_file_as(&f.bytes, &ext).map_err(|e| Fail::Bad(e.to_string()))?;
    if assets::is_svg_ext(&ext) && !draw(t, dir, &a.name, o, budget)? {
        return Ok(false);
    }
    write_new(dir, &a.name, &f.bytes, o.write_file)?;
    assets::mark_have(conn, &a.name, &sha, f.bytes.len() as i64)?;
    Ok(true)
}

/// A download's hidden file left over an hour: a crash cut it off.
const CUT_OFF_AFTER: std::time::Duration = std::time::Duration::from_secs(3600);

/// The hidden files of downloads a crash cut off (`.download-…`, over
/// `CUT_OFF_AFTER` old) in `dir`, removed: once per folder for each run
/// of the app, so a round doesn't list the folder each time. A fresh one
/// may be another round's under way; nothing else is touched.
fn remove_cut_off_downloads(dir: &Path) {
    static SWEPT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    {
        let mut swept = SWEPT.lock().unwrap_or_else(|e| e.into_inner());
        if swept.iter().any(|d| d == dir) {
            return;
        }
        swept.push(dir.to_path_buf());
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let old = e.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > CUT_OFF_AFTER);
        if old && e.file_name().to_string_lossy().starts_with(".download-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A writer that keeps its own error, so a full disk here is told apart
/// from the hub's trouble.
struct Kept<'a> {
    file: &'a mut std::fs::File,
    write: fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
    err: Option<std::io::Error>,
}

impl std::io::Write for Kept<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match (self.write)(self.file, b) {
            Ok(()) => Ok(b.len()),
            Err(e) => {
                self.err = Some(std::io::Error::new(e.kind(), e.to_string()));
                Err(e)
            }
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Download recording `a` (up to 200 MiB): `fetch_streamed`, checked as
/// one (`check_m4a_file`).
fn fetch_recording(conn: &Connection, t: &dyn Transport, dir: &Path, a: &Asset, o: &FileOptions, budget: &mut usize) -> Result<bool, Fail> {
    let path = assets::file_path_in(dir, &a.name).ok_or_else(|| Fail::Bad(format!("not a name for a file: {:?}", a.name)))?;
    std::fs::create_dir_all(dir).map_err(io_fail)?;
    let check = |tmp: &Path, _: &str| {
        std::fs::File::open(tmp)
            .map_err(io_fail)
            .and_then(|mut f| learning_skills_store::audio::check_m4a_file(&mut f).map_err(|_| Fail::Bad(assets::ImageError::NotARecording.to_string())))
    };
    fetch_streamed(conn, t, &path, a, o, budget, (assets::MAX_RECORDING_BYTES, &check))
}

/// Download File block file `a` (`files/<bare>`, up to 50 MB) into
/// `assets/files/`: `fetch_streamed`, checked as the hub checks an
/// upload (`files::check_file`: its kind, size, content and hash-led name).
fn fetch_file(conn: &Connection, t: &dyn Transport, assets_dir: &Path, bare: &str, a: &Asset, o: &FileOptions, budget: &mut usize) -> Result<bool, Fail> {
    let path = files::dest_in(assets_dir, bare).ok_or_else(|| Fail::Bad(format!("not a place for a file: {bare:?}")))?;
    let check = |tmp: &Path, sha: &str| files::check_file(bare, tmp, sha).map_err(|e| Fail::Bad(e.to_string()));
    fetch_streamed(conn, t, &path, a, o, budget, (files::MAX_BYTES as u64, &check))
}

/// How a streamed download is checked: at most so many bytes, then the
/// file (given its hash) before it gets its name.
type Checked<'a> = (u64, &'a dyn Fn(&Path, &str) -> Result<(), Fail>);

/// Download `a` (at most `max` bytes), never held: into a hidden file next
/// to `path` as it comes, synced, then hashed through and checked
/// (`check`, given the file and its hash), and only then given its name
/// (never replacing a file there). `false`: the hub hasn't it yet.
fn fetch_streamed(conn: &Connection, t: &dyn Transport, path: &Path, a: &Asset, o: &FileOptions, budget: &mut usize, (max, check): Checked) -> Result<bool, Fail> {
    let dir = path.parent().ok_or_else(|| Fail::Bad("no folder".into()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".download-{}-{nanos}", std::process::id()));
    let came = (|| -> Result<Option<String>, Fail> {
        let mut file = std::fs::File::create_new(&tmp).map_err(io_fail)?;
        let mut out = Kept { file: &mut file, write: o.write_part, err: None };
        *budget = budget.saturating_sub(1);
        let said = match t.get_into(&a.name, &mut out, max) {
            Ok(said) => said,
            Err(e) => {
                return Err(match (out.err.take(), e) {
                    (Some(io), _) => io_fail(io),
                    (None, TransportError::Permanent(m) | TransportError::TooBig(m)) => Fail::Bad(m),
                    (None, e) => Fail::Stop(e),
                });
            }
        };
        if said.is_some() {
            file.sync_all().map_err(io_fail)?;
        }
        Ok(said)
    })();
    let checked = came.and_then(|said| {
        let Some(said) = said else { return Ok(None) };
        let (sha, size) = assets::sha256_file(&tmp).map_err(io_fail)?;
        if sha != said.to_ascii_lowercase() || a.sha256.as_ref().is_some_and(|known| *known != sha) {
            return Err(Fail::Bad(format!("the hash doesn't match ({size} bytes came)")));
        }
        check(&tmp, &sha)?;
        Ok(Some((sha, size)))
    });
    let (sha, size) = match checked {
        Ok(Some(v)) => v,
        Ok(None) => {
            let _ = std::fs::remove_file(&tmp);
            return Ok(false);
        }
        Err(f) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(f);
        }
    };
    // Linked to its name, which never replaces a file there: one that came
    // meanwhile (another round, a copy) is kept, and taken for the
    // recording only if it has the same bytes.
    let placed = std::fs::hard_link(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    match placed {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !assets::sha256_file(path).is_ok_and(|(there, _)| there == sha) {
                return Err(Fail::Bad("another file with other bytes is here under its name".into()));
            }
        }
        Err(e) => return Err(io_fail(e)),
    }
    assets::mark_have(conn, &a.name, &sha, size as i64)?;
    Ok(true)
}

/// What the phone shows for SVG `name`: the PNG the hub draws, next to
/// it, checked the same way, if it isn't here yet. `false`: the hub
/// hasn't got the SVG.
fn draw(t: &dyn Transport, dir: &Path, name: &str, o: &FileOptions, budget: &mut usize) -> Result<bool, Fail> {
    let png = svg_png_name(name);
    if assets::path_in(dir, &png).is_some_and(|p| p.is_file()) {
        return Ok(true);
    }
    let Some(drawn) = get(t, name, Some(o.svg_width), budget)? else { return Ok(false) };
    if assets::sha256_hex(&drawn.bytes) != drawn.sha256.to_ascii_lowercase() {
        return Err(Fail::Bad("the drawn PNG's hash doesn't match".into()));
    }
    assets::check_picture_as(&drawn.bytes, "png").map_err(|e| Fail::Bad(e.to_string()))?;
    write_new(dir, &png, &drawn.bytes, o.write_file)?;
    Ok(true)
}

/// SVGs this device has and the hub too (made here, or written by a
/// pack's import) whose drawing isn't here: they never came down, so
/// `fetch` never drew them.
fn undrawn(conn: &Connection, dir: &Path) -> rusqlite::Result<Vec<String>> {
    let names: Vec<String> =
        conn.prepare("SELECT name FROM assets WHERE have = 1 AND pushed = 1 ORDER BY rowid")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(names
        .into_iter()
        .filter(|n| assets::is_svg_ext(n.rsplit_once('.').map_or("", |(_, e)| e)))
        .filter(|n| assets::path_in(dir, n).is_some_and(|p| p.is_file()))
        .filter(|n| assets::path_in(dir, &svg_png_name(n)).is_none_or(|p| !p.is_file()))
        .collect())
}

/// Write `name` in `dir` if it isn't there: under a hidden name first,
/// then renamed. Never replaces a file.
fn write_new(dir: &Path, name: &str, bytes: &[u8], write: fn(&Path, &[u8]) -> std::io::Result<()>) -> Result<PathBuf, Fail> {
    let path = assets::file_path_in(dir, name).ok_or_else(|| Fail::Bad(format!("not a name for a file: {name:?}")))?;
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(io_fail)?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".download-{}-{nanos}", std::process::id()));
    let done = write(&tmp, bytes).and_then(|_| {
        // Another round may have written it meanwhile: keep that one.
        if path.exists() { std::fs::remove_file(&tmp) } else { std::fs::rename(&tmp, &path) }
    });
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_fail(e));
    }
    Ok(path)
}

/// A file that couldn't be written: a full disk stops the pictures for
/// the round; anything else is this picture's failure.
fn io_fail(e: std::io::Error) -> Fail {
    if e.kind() == std::io::ErrorKind::StorageFull { Fail::Full } else { Fail::Bad(e.to_string()) }
}

/// The hub hasn't got `name` yet (or it came bad): to the back of the
/// queue, so the others go first next round.
/// A row's sha256, size, mime, created_at, have and pushed.
type Row = (Option<String>, Option<i64>, Option<String>, i64, bool, bool);

/// To the back of its queue (downloads and uploads go by rowid): the same
/// row, written again.
fn requeue(conn: &Connection, name: &str) -> rusqlite::Result<()> {
    let row: Option<Row> = conn
        .query_row("SELECT sha256, size, mime, created_at, have, pushed FROM assets WHERE name = ?", params![name], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .ok();
    let Some((sha, size, mime, created, have, pushed)) = row else { return Ok(()) };
    learning_skills_store::in_tx(conn, || {
        conn.execute("DELETE FROM assets WHERE name = ?", params![name])?;
        conn.execute(
            "INSERT INTO assets(name, sha256, size, mime, created_at, have, pushed) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![name, sha, size, mime, created, have, pushed],
        )?;
        Ok(())
    })
}
