//! Export as Markdown, the writer (docs/design/export-markdown.md §4, §7):
//! a plan from `format::export`, written into a folder he picked.
//!
//! - It only creates. A tree goes into a new folder made here; every file
//!   in it is opened `create_new` and refuses to follow a link. One note
//!   goes where the save dialog said, which asked before replacing.
//! - It reads only files inside the app's own `assets/` and `audio/`, by
//!   their canonical paths, each opened without following a link.
//! - It logs nothing: what went wrong is in the summary, for the screen.

use learning_skills_core::BlockKind;
use learning_skills_core::format::export::{self, Links, Plan, Source};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The largest recording or file copied: past it, left out and said.
const MAX_OTHER_BYTES: u64 = 1 << 30;

/// Bytes copied between two `go_on` asks in one copy.
const PART: usize = 1 << 20;

/// What was written, and what wasn't.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// The folder made (a tree) or the file written (one note).
    pub at: PathBuf,
    pub files: usize,
    pub copied: usize,
    /// The copies that failed, by their name in the assets folder.
    pub not_copied: Vec<String>,
}

/// A block's file, if it may be copied: its canonical path inside the
/// app's own `assets/` (pictures and drawings) or `audio/` (recordings).
/// Anything else, a link leading out included, isn't.
pub fn source_for(kind: &BlockKind, assets: &Path, audio: &Path) -> Option<Source> {
    let (src, dirs): (&str, &[&Path]) = match kind {
        BlockKind::Image { src, .. } => (src, &[assets]),
        BlockKind::Audio { src, .. } => (src, &[audio]),
        BlockKind::File { path, .. } => (path, &[assets, audio]),
        _ => return None,
    };
    if src.is_empty() {
        return None;
    }
    let path = if Path::new(src).is_absolute() {
        PathBuf::from(src)
    } else {
        // A picture's bare name: one checked component in `assets/`.
        learning_skills_store::assets::path_in(assets, src)?
    };
    let real = path.canonicalize().ok()?;
    let inside = dirs.iter().any(|d| d.canonicalize().is_ok_and(|d| real.parent() == Some(d.as_path())));
    if !inside {
        return None;
    }
    let name = real.file_name()?.to_str()?.to_string();
    Some(Source { from: real.to_str()?.to_string(), name })
}

/// The assets folder's name beside `file` (one note): `assets`, else
/// `<stem> assets`, `<stem> assets 2`… whichever isn't there yet.
pub fn free_assets_name(file: &Path) -> String {
    let dir = file.parent().unwrap_or(Path::new("."));
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled");
    // Room for " assets 999" within the longest name the plan keeps
    // (`format::export::file_name`'s 120 bytes): the stem cut at a
    // character.
    let mut cut = stem.len().min(100);
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    let stem = stem[..cut].trim_end();
    // Each name as the plan will clean it (`file_name`), so the one
    // checked is the one made.
    let mut name = export::file_name(export::ASSETS);
    let mut n = 1;
    while fs::symlink_metadata(dir.join(&name)).is_ok() {
        name = export::file_name(&if n == 1 { format!("{stem} assets") } else { format!("{stem} assets {n}") });
        n += 1;
    }
    name
}

/// A tree export: a new folder in `picked` named after the note (` 2`,
/// ` 3`… if that's there), and everything inside it.
#[cfg(test)]
pub fn write_tree(plan: &Plan, picked: &Path) -> io::Result<Summary> {
    write_tree_with(plan, picked, &Run::default())
}

/// How a write goes on: `go_on` is asked before each file and copy (a
/// Cancel answers `Interrupted`); `summary`, the link style and the time
/// for a tree's `Export summary.txt`; `progress`, told `(done, of)`
/// after each file and copy (a failed copy counts as done), for
/// "Exporting… N of M"; `content`, each file's bytes by its place in
/// `plan.files` (a PDF export's pages), else its text.
pub struct Run<'a> {
    pub go_on: &'a dyn Fn() -> io::Result<()>,
    pub summary: Option<(Links, i64)>,
    pub progress: &'a dyn Fn(usize, usize),
    pub content: Option<&'a dyn Fn(usize) -> io::Result<Vec<u8>>>,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Run { go_on: &|| Ok(()), summary: None, progress: &|_, _| {}, content: None }
    }
}

impl Run<'_> {
    /// File `i`'s bytes: the caller's, or its text.
    fn bytes(&self, plan: &Plan, i: usize) -> io::Result<Vec<u8>> {
        match self.content {
            Some(c) => c(i),
            None => Ok(plan.files.get(i).map(|f| f.text.clone().into_bytes()).unwrap_or_default()),
        }
    }
}

/// `plan`'s steps for `progress`: its files, then its copies.
pub fn steps(plan: &Plan) -> usize {
    plan.files.len().max(1) + plan.copies.len()
}

impl Run<'_> {
    fn tell(&self, plan: &Plan, summary: &Summary) {
        (self.progress)(summary.files + summary.copied + summary.not_copied.len(), steps(plan));
    }
}

/// What this export made, in order: only these are removed if it stops.
#[derive(Default)]
struct Made {
    dirs: HashSet<PathBuf>,
    order: Vec<(PathBuf, bool)>,
}

impl Made {
    fn dir(&mut self, d: PathBuf) {
        self.dirs.insert(d.clone());
        self.order.push((d, true));
    }

    fn file(&mut self, f: PathBuf) {
        self.order.push((f, false));
    }

    /// Newest first: a file only while it's still a plain file (never a
    /// link put in its place), a folder only once it's empty. Anything
    /// that was there before, or that someone put in meanwhile, stays.
    fn take_back(&self) {
        for (p, dir) in self.order.iter().rev() {
            if *dir {
                let _ = fs::remove_dir(p);
            } else if fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file()) {
                let _ = fs::remove_file(p);
            }
        }
    }
}

/// `write_tree`, with `run`: stopped or failed part-way, what it made is
/// taken back, and the picked folder is as it was.
pub fn write_tree_with(plan: &Plan, picked: &Path, run: &Run) -> io::Result<Summary> {
    // One plain name (a one-note plan has none): never `picked` itself.
    if !plain_part(&plan.folder) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a folder name"));
    }
    let mut n = 1;
    let root = loop {
        let name = if n == 1 { plan.folder.clone() } else { format!("{} {n}", plan.folder) };
        let at = picked.join(&name);
        match fs::create_dir(&at) {
            Ok(()) => break at,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    let mut made = Made::default();
    made.dir(root.clone());
    let mut summary = Summary { at: root.clone(), ..Summary::default() };
    match write_into(plan, &root, &mut summary, &mut made, run) {
        Ok(()) => Ok(summary),
        Err(e) => {
            made.take_back();
            Err(e)
        }
    }
}

/// One note: its file at `file` (the save dialog's path, which asked
/// before replacing), its copies beside it in the folder the plan names
/// (a new one: one that's there is never written into).
#[cfg(test)]
pub fn write_one(plan: &Plan, file: &Path) -> io::Result<Summary> {
    write_one_with(plan, file, &Run::default())
}

/// `write_one`, with `run`. The copies first and the note's file last, by
/// a rename, so a stop or failure at any point leaves the file he chose
/// as it was (and the copies' folder goes again).
pub fn write_one_with(plan: &Plan, file: &Path, run: &Run) -> io::Result<Summary> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut made = Made::default();
    let mut summary = Summary { at: file.to_path_buf(), ..Summary::default() };
    let done = (|| {
        for c in &plan.copies {
            make_dirs(dir, &inside(dir, &c.to)?, &mut made)?;
        }
        copy_all(plan, dir, &mut made, &mut summary, run)?;
        (run.go_on)()?;
        let text = run.bytes(plan, 0)?;
        // Never through a link: one at the dialog's path is refused.
        if fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::other("the chosen file is a link"));
        }
        // The text in a new file beside it, then renamed over it last:
        // until then his file is as it was, and a failure takes the temp
        // file back. (A rename replaces a link put there meanwhile; it
        // never writes through it.)
        // A short name of its own (his may be near the longest a drive
        // takes), and the next one if an earlier crash left it.
        let mut n = 1;
        let (temp, mut f) = loop {
            let temp = dir.join(format!(".export-{}-{n}.tmp", std::process::id()));
            match new_file(&temp) {
                Ok(f) => break (temp, f),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => n += 1,
                Err(e) => return Err(e),
            }
        };
        made.file(temp.clone());
        f.write_all(&text)?;
        f.sync_all()?;
        drop(f);
        (run.go_on)()?;
        fs::rename(&temp, file)?;
        summary.files = 1;
        run.tell(plan, &summary);
        Ok(())
    })();
    match done {
        Ok(()) => Ok(summary),
        Err(e) => {
            made.take_back();
            Err(e)
        }
    }
}

/// The plan's files and copies under `root`, which this export made, and
/// the summary file last.
fn write_into(plan: &Plan, root: &Path, summary: &mut Summary, made: &mut Made, run: &Run) -> io::Result<()> {
    for (i, f) in plan.files.iter().enumerate() {
        (run.go_on)()?;
        let path = inside(root, &f.path)?;
        let bytes = run.bytes(plan, i)?;
        make_dirs(root, &path, made)?;
        let mut out = new_file(&path)?;
        made.file(path);
        out.write_all(&bytes)?;
        summary.files += 1;
        run.tell(plan, summary);
    }
    for c in &plan.copies {
        make_dirs(root, &inside(root, &c.to)?, made)?;
    }
    copy_all(plan, root, made, summary, run)?;
    if let Some((links, now)) = run.summary {
        (run.go_on)()?;
        let path = root.join(export::SUMMARY_FILE);
        let mut out = new_file(&path)?;
        made.file(path);
        out.write_all(export::summary_text(plan, links, now, &summary.not_copied).as_bytes())?;
    }
    Ok(())
}

/// `rel` (the plan's `/`-separated path) under `root`, refused unless
/// each part is one plain name.
fn inside(root: &Path, rel: &str) -> io::Result<PathBuf> {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        if !plain_part(part) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a path outside the export"));
        }
        p.push(part);
    }
    Ok(p)
}

/// One name a path may hold: not empty, `.` or `..`, no leading dot, no
/// `/` or `\`.
fn plain_part(part: &str) -> bool {
    !(part.is_empty() || part == "." || part == ".." || part.starts_with('.') || part.contains('/') || part.contains('\\'))
}

/// The folders between `root` and `path`, each made here: one that's
/// there already and wasn't made by this export is refused.
fn make_dirs(root: &Path, path: &Path, made: &mut Made) -> io::Result<()> {
    let Some(parent) = path.parent() else { return Ok(()) };
    let mut dirs = Vec::new();
    let mut d = parent;
    while d != root {
        dirs.push(d.to_path_buf());
        d = d.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path outside the export"))?;
    }
    for d in dirs.into_iter().rev() {
        if made.dirs.contains(&d) {
            continue;
        }
        fs::create_dir(&d)?;
        made.dir(d);
    }
    Ok(())
}

/// A new file: never one that's there, never through a link.
fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).open(path)
}

/// Each copy; one that fails is said, and the rest go on. A stop ends
/// them.
fn copy_all(plan: &Plan, root: &Path, made: &mut Made, summary: &mut Summary, run: &Run) -> io::Result<()> {
    for c in &plan.copies {
        (run.go_on)()?;
        let ok = match inside(root, &c.to) {
            Err(e) => Err(e),
            Ok(to) if !to.parent().is_some_and(|p| made.dirs.contains(p)) => Err(io::Error::other("its folder wasn't made by this export")),
            // A stop inside a copy (`?`) ends the export; a copy that
            // fails is only said.
            Ok(to) => copy_one(Path::new(&c.from), &to, run.go_on)?.map(|()| made.file(to)),
        };
        match ok {
            Ok(()) => summary.copied += 1,
            Err(_) => summary.not_copied.push(c.to.rsplit('/').next().unwrap_or("").to_string()),
        }
        run.tell(plan, summary);
    }
    Ok(())
}

/// A source opened without following a link and checked as a regular file
/// on its open handle, at most its kind's size: the file and that size.
fn open_source(from: &Path) -> io::Result<(File, u64)> {
    let src = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(from)?;
    let meta = src.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("not a file"));
    }
    let ext = from.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let cap = match ext.as_str() {
        "svg" => learning_skills_store::assets::MAX_SVG_BYTES,
        e if learning_skills_store::assets::EXTS.contains(&e) => learning_skills_store::assets::MAX_BYTES,
        _ => MAX_OTHER_BYTES,
    };
    if meta.len() > cap {
        return Err(io::Error::other("too big"));
    }
    Ok((src, cap))
}

/// A source's bytes (a picture for a PDF's page), by the copies' rules
/// (`open_source`): `from` is a `source_for` path. Never more than its
/// kind's size, even if it grows while read.
pub fn read_source(from: &Path) -> io::Result<Vec<u8>> {
    let (src, cap) = open_source(from)?;
    let mut out = Vec::new();
    src.take(cap + 1).read_to_end(&mut out)?;
    if out.len() as u64 > cap {
        return Err(io::Error::other("too big"));
    }
    Ok(out)
}

/// One copy: the source opened without following a link and checked as
/// a regular file on its open handle, at most its kind's size. Asks
/// `go_on` between parts, so a Cancel answers within a big recording:
/// the outer error is that stop, the inner one the copy failing (both
/// leave no part of the file).
fn copy_one(from: &Path, to: &Path, go_on: &dyn Fn() -> io::Result<()>) -> io::Result<io::Result<()>> {
    let (src, cap) = match open_source(from) {
        Ok(o) => o,
        Err(e) => return Ok(Err(e)),
    };
    let mut out = match new_file(to) {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    // Too big, cut off part-way (gone, a full disk) or stopped: no half a
    // file for the Markdown to point at.
    let mut src = src.take(cap + 1);
    let mut buf = vec![0; PART];
    let mut n: u64 = 0;
    let copied = loop {
        let got = match src.read(&mut buf) {
            Ok(0) => break Ok(Ok(())),
            Ok(got) => got,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => break Ok(Err(e)),
        };
        n += got as u64;
        if n > cap {
            break Ok(Err(io::Error::other("too big")));
        }
        if let Err(e) = out.write_all(&buf[..got]) {
            break Ok(Err(e));
        }
        if let Err(e) = go_on() {
            break Err(e);
        }
    };
    if !matches!(copied, Ok(Ok(()))) {
        drop(out);
        let _ = fs::remove_file(to);
    }
    copied
}

#[cfg(test)]
#[path = "export_md_tests.rs"]
mod tests;
