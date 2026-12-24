//! The app's automatic backups (`library.db.<label>-<time>`, made before a
//! migration) and keeping only the newest five of them.
//!
//! - **The manifest** (`backups.json` next to the library) is the only
//!   proof a file is one of the app's automatic backups: a name can't be,
//!   since builders made `pre-…` copies by hand, and Back Up Now's
//!   `backup-` copies are the same pattern on every device. It's a file,
//!   not a table, so a restored or replaced library.db carries no stale
//!   record. An entry is written only after the backup is complete and
//!   passed `integrity_check`.
//! - **Pruning** runs only right after a new automatic backup was made,
//!   checked and recorded: never at launch, never from Settings. It works
//!   from the manifest's names alone (no folder sweep), and removes a file
//!   only when every check in `removable` holds.
//! - **Older backups** made before this version aren't recorded: they
//!   are only listed (`old_backups`), and removed by the exact names he
//!   ticks (`remove_old_backups`).
//!
//! Only this library's own entries count (their names start with its file
//! name), so a folder shared by two libraries keeps each one's backups.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The labels of the backups the app makes by itself.
pub const AUTO_LABELS: [&str; 4] = ["pre-sync", "pre-chat-session", "pre-chat-sync", "pre-ai-marks"];
/// Next to the library.
pub const MANIFEST: &str = "backups.json";
/// The automatic backups kept.
pub const KEEP: usize = 5;
/// Beside a SQLite file, holding its pages (note text too): they go with it.
const SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub label: String,
    pub bytes: u64,
    pub created_ms: i64,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub backups: Vec<Entry>,
}

/// A backup from before this version: not recorded, so only listed.
#[derive(Clone, Debug, PartialEq)]
pub struct OldBackup {
    pub name: String,
    /// With its `-wal`, `-shm` and `-journal`, which go with it.
    pub bytes: u64,
    /// Its last change, in seconds since 1970.
    pub created: i64,
}

/// What `remove_old_backups` did, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Removed {
    pub removed: Vec<String>,
    pub refused: Vec<String>,
}

#[cfg(test)]
thread_local! {
    /// The next backup's file is spoiled before its check.
    pub(crate) static DAMAGE_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The next manifest write stops after its temp file, before the rename.
    pub(crate) static CRASH_BEFORE_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// An automatic backup of `conn`'s library at `db`, labelled `label` (one
/// of `AUTO_LABELS`): made (`backup_db`), checked, recorded, then the
/// older ones beyond the newest five removed. A copy that fails its check
/// isn't recorded and is removed, by the one path just written (kept, each
/// launch would leave one more, never pruned); nothing is pruned then.
/// A failure to record or prune doesn't fail the backup.
pub fn auto_backup(conn: &Connection, db: &Path, label: &str) -> Result<PathBuf, String> {
    if !AUTO_LABELS.contains(&label) {
        return Err(format!("{label} isn't an automatic backup's label"));
    }
    // The copy under a conversion's time limit (`backup_db`): each of
    // these is made before a conversion, with the engine's lock held.
    let made = crate::backup_db(conn, db, label, crate::conversion_backup_limit())?.path;
    #[cfg(test)]
    if DAMAGE_NEXT.with(|f| f.get()) {
        fs::write(&made, b"not a database").map_err(|e| e.to_string())?;
    }
    let ok = Connection::open_with_flags(&made, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)))
        .is_ok_and(|r| r == "ok");
    if !ok {
        // Only `made`: `backup_db` refuses a name that's there already, so
        // this path is the file it just wrote. No pattern, no folder
        // listing, and no side files: the copy has none (one file, opened
        // read-only for its check).
        let gone = match fs::remove_file(&made) {
            Ok(()) => "it was removed".to_string(),
            Err(e) => format!("it couldn't be removed ({e})"),
        };
        return Err(format!("the backup {} didn't pass its check, so {gone} and isn't counted", crate::for_log(&made.display().to_string())));
    }
    let (Some(dir), Some(name)) = (made.parent(), made.file_name().and_then(|n| n.to_str())) else { return Ok(made) };
    let bytes = fs::metadata(&made).map(|m| m.len()).unwrap_or(0);
    let mut m = match load(dir) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("learning-skills: {e}; this backup isn't recorded and none is removed");
            return Ok(made);
        }
    };
    m.backups.push(Entry { name: name.to_string(), label: label.to_string(), bytes, created_ms: crate::now_ms() as i64, kind: "automatic".into() });
    if let Err(e) = write_manifest(dir, &m) {
        eprintln!("learning-skills: the backup's record wasn't written ({}); nothing pruned", crate::for_log(&e));
        return Ok(made);
    }
    prune_automatic(db, name);
    Ok(made)
}

/// Removes this library's recorded automatic backups beyond the newest
/// `KEEP`, with the `-wal` and `-shm` beside each, but only when
/// `just_made` is the newest recorded one and is there: called right
/// after `auto_backup` recorded it. Returns how many were removed.
///
/// An entry whose file isn't safe to remove (`removable`) is dropped from
/// the manifest and its file left; one whose remove failed stays recorded
/// for the next time.
pub fn prune_automatic(db: &Path, just_made: &str) -> usize {
    let (Some(dir), Some(lib)) = (db.parent(), db.file_name().and_then(|n| n.to_str())) else { return 0 };
    let Ok(mut m) = load(dir) else { return 0 };
    let mut ours: Vec<Entry> = m.backups.iter().filter(|e| e.name.starts_with(&format!("{lib}."))).cloned().collect();
    ours.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.name.cmp(&a.name)));
    let newest_is_it = ours.first().is_some_and(|e| e.name == just_made) && plain_file(&dir.join(just_made));
    if !newest_is_it || ours.len() <= KEEP {
        return 0;
    }
    let mut removed = 0;
    let mut drop_names = vec![];
    for e in &ours[KEEP..] {
        match removable(dir, lib, e) {
            Err(why) => {
                eprintln!("learning-skills: not removing an old backup ({why}); no longer counted");
                drop_names.push(e.name.clone());
            }
            Ok(path) => match fs::remove_file(&path) {
                Ok(()) => {
                    for side in SIDE_FILES {
                        let p = dir.join(format!("{}{side}", e.name));
                        if plain_file(&p) {
                            let _ = fs::remove_file(p);
                        }
                    }
                    removed += 1;
                    drop_names.push(e.name.clone());
                }
                Err(err) => eprintln!("learning-skills: an old backup couldn't be removed ({}): {err}", crate::for_log(&path.display().to_string())),
            },
        }
    }
    m.backups.retain(|e| !drop_names.contains(&e.name));
    if let Err(e) = write_manifest(dir, &m) {
        eprintln!("learning-skills: the backups' record wasn't updated ({})", crate::for_log(&e));
    }
    removed
}

/// The path to remove for a recorded entry, if every check holds: one
/// path component with no `/`, `..` or NUL; named `<lib>.<label>-<time>`
/// with an automatic label; resolved, its folder is the app's exactly; a
/// plain file, not a link; and its size as recorded (if not, he put
/// something else there).
fn removable(dir: &Path, lib: &str, e: &Entry) -> Result<PathBuf, String> {
    let label = automatic_label(lib, &e.name).ok_or("not named like an automatic backup")?;
    if label != e.label {
        return Err("its label isn't the one recorded".into());
    }
    let path = in_folder(dir, &e.name)?;
    let len = fs::symlink_metadata(&path).map_err(|_| "not there")?.len();
    if len != e.bytes {
        return Err("its size changed since it was made".into());
    }
    Ok(path)
}

/// `name`'s path in `dir`, if it's one plain component, a plain file (not
/// a link), and resolved, its folder is `dir` exactly.
fn in_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains('/') || name.contains('\0') || name == "." || name == ".." || name.contains("..") {
        return Err("not one plain name".into());
    }
    let path = dir.join(name);
    if !plain_file(&path) {
        return Err("not a plain file".into());
    }
    let real = fs::canonicalize(&path).map_err(|_| "not there")?;
    let home = fs::canonicalize(dir).map_err(|_| "the folder isn't there")?;
    if real.parent() != Some(home.as_path()) {
        return Err("outside the app's folder".into());
    }
    Ok(path)
}

fn plain_file(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
}

/// `<lib>.<label>-<time>` with `<label>` automatic and `<time>` digits or
/// `timestamp`'s form (`YYYYMMDD-HHMMSSZ`): the label.
fn automatic_label<'a>(lib: &str, name: &'a str) -> Option<&'a str> {
    let rest = name.strip_prefix(lib)?.strip_prefix('.')?;
    AUTO_LABELS.iter().find_map(|&l| {
        let time = rest.strip_prefix(l)?.strip_prefix('-')?;
        is_time(time).then(|| &rest[..l.len()])
    })
}

fn is_time(t: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if digits(t) {
        return true;
    }
    match t.strip_suffix('Z').and_then(|t| t.split_once('-')) {
        Some((d, h)) => d.len() == 8 && h.len() == 6 && digits(d) && digits(h),
        None => false,
    }
}

/// The manifest in `dir`: empty if there's none yet. One that's there but
/// doesn't read is an error, and is left as it is: written over, the
/// backups it recorded would silently stop counting.
fn load(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join(MANIFEST);
    match fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
        Err(e) => Err(format!("the backups' record can't be read ({e}), so it's left as it is")),
        Ok(b) => serde_json::from_slice(&b).map_err(|_| "the backups' record doesn't read, so it's left as it is".to_string()),
    }
}

/// The manifest in `dir`, for showing: empty if there's none or it
/// doesn't read.
pub fn read_manifest(dir: &Path) -> Manifest {
    load(dir).unwrap_or_default()
}

/// Writes the manifest whole or not at all: a temp file (0600), synced,
/// then renamed over the old one.
pub fn write_manifest(dir: &Path, m: &Manifest) -> Result<(), String> {
    let tmp = dir.join(format!("{MANIFEST}.tmp"));
    let body = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&tmp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(&body).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
    drop(f);
    #[cfg(test)]
    if CRASH_BEFORE_RENAME.with(|f| f.get()) {
        return Err("stopped before the rename".into());
    }
    fs::rename(&tmp, dir.join(MANIFEST)).map_err(|e| e.to_string())
}

/// Backups from before this version: every `<lib>.pre-<label>-<time>`
/// plain file in the library's folder that isn't recorded (any label: the
/// old ones have labels the app no longer makes). Back Up Now's `backup-`
/// copies, `-wal`/`-shm`/`.partial` files and folders aren't in it.
pub fn old_backups(db: &Path) -> Vec<OldBackup> {
    let (Some(dir), Some(lib)) = (db.parent(), db.file_name().and_then(|n| n.to_str())) else { return vec![] };
    // Unreadable, it can't tell which are recorded: none is offered.
    let Ok(m) = load(dir) else { return vec![] };
    let recorded: Vec<String> = m.backups.into_iter().map(|e| e.name).collect();
    let mut out: Vec<OldBackup> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if !is_old_name(lib, &name) || recorded.contains(&name) {
                return None;
            }
            let m = fs::symlink_metadata(e.path()).ok().filter(|m| m.file_type().is_file())?;
            let created = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            let beside: u64 = SIDE_FILES.iter().filter_map(|s| fs::symlink_metadata(dir.join(format!("{name}{s}"))).ok().filter(|m| m.file_type().is_file())).map(|m| m.len()).sum();
            Some(OldBackup { name, bytes: m.len() + beside, created })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// `<lib>.pre-<label>-<time>`, `<label>` letters, digits and dashes.
fn is_old_name(lib: &str, name: &str) -> bool {
    let Some(rest) = name.strip_prefix(lib).and_then(|r| r.strip_prefix(".pre-")) else { return false };
    if [".partial", "-wal", "-shm", "-journal"].iter().any(|s| rest.ends_with(s)) {
        return false;
    }
    rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && rest.contains('-')
}

/// Removes exactly the old backups named, with the `-wal`, `-shm` and
/// `-journal` beside each (plain files only), each checked as pruning checks
/// (one plain name, named `<lib>.pre-…`, not recorded, a plain file in the
/// library's own folder); any other is refused and left.
pub fn remove_old_backups(db: &Path, names: &[String]) -> Removed {
    let mut out = Removed::default();
    let (Some(dir), Some(lib)) = (db.parent(), db.file_name().and_then(|n| n.to_str())) else {
        out.refused = names.to_vec();
        return out;
    };
    let Ok(m) = load(dir) else {
        out.refused = names.to_vec();
        return out;
    };
    let recorded: Vec<String> = m.backups.into_iter().map(|e| e.name).collect();
    for name in names {
        let ok = is_old_name(lib, name) && !recorded.contains(name);
        match ok.then(|| in_folder(dir, name)) {
            Some(Ok(path)) => match fs::remove_file(&path) {
                Ok(()) => {
                    for side in SIDE_FILES {
                        let p = dir.join(format!("{name}{side}"));
                        if plain_file(&p) {
                            let _ = fs::remove_file(p);
                        }
                    }
                    out.removed.push(name.clone());
                }
                Err(e) => {
                    eprintln!("learning-skills: an old backup couldn't be removed ({}): {e}", crate::for_log(&path.display().to_string()));
                    out.refused.push(name.clone());
                }
            },
            _ => out.refused.push(name.clone()),
        }
    }
    out
}

/// He answered the one-off offer to remove older backups (removed or
/// kept them): it isn't made again.
const META_OLD_BACKUPS_ANSWERED: &str = "old_backups_answered";

pub fn old_backups_answered(conn: &Connection) -> bool {
    crate::read_meta_in(conn, META_OLD_BACKUPS_ANSWERED).is_some()
}

pub fn set_old_backups_answered(conn: &Connection) -> rusqlite::Result<()> {
    crate::write_meta_in(conn, META_OLD_BACKUPS_ANSWERED, "1")
}

#[cfg(test)]
#[path = "backups_tests.rs"]
mod tests;
