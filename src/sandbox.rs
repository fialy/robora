//! A throwaway run of the app (`throwaway-launch.md`): `LSKILLS_SANDBOX=<folder>`
//! (or `--sandbox <folder>`) keeps the library, `assets/` and the MCP
//! sockets in that folder, never starts the hub or Bonjour, uses its own
//! Keychain entry and no account server unless `LSKILLS_SERVER` names one,
//! and marks the window " — test". `HOME` stays the real one, so Claude
//! Code and Ollama are found. `--sandbox-seed <library>` copies a library
//! in first, with its hub off.
//!
//! An app with another bundle ID than Robora's own is a test copy, and
//! always a throwaway run, however it was opened (the Dock, Finder, after a
//! restart): with no folder named, it has one of its own, kept from one
//! run to the next (`copys_folder`), or it doesn't start.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The variable that turns it on.
pub const VAR: &str = "LSKILLS_SANDBOX";

static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests only: this thread runs as a throwaway run (or not).
#[cfg(test)]
pub fn set_test_on(on: bool) {
    TEST_ON.with(|t| t.set(on));
}

/// The throwaway run's folder, if this is one.
pub fn folder() -> Option<&'static Path> {
    FOLDER.get().and_then(|f| f.as_deref())
}

/// Whether this is a throwaway run.
pub fn on() -> bool {
    #[cfg(test)]
    if TEST_ON.with(|t| t.get()) || TEST_FOLDER.with(|f| f.borrow().is_some()) {
        return true;
    }
    folder().is_some()
}

#[cfg(test)]
thread_local! {
    static TEST_FOLDER: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Tests only: this thread runs as a throwaway run in `dir` (for `guard`).
#[cfg(test)]
pub fn set_test_folder(dir: Option<PathBuf>) {
    TEST_FOLDER.with(|f| *f.borrow_mut() = dir);
}

/// In a throwaway run, the app's data folder `dir` must be the run's own
/// folder or inside it; anything else (code that found its way to the
/// real library) stops the app before it opens anything there.
pub fn guard(dir: &Path) {
    #[cfg(test)]
    let run = TEST_FOLDER.with(|f| f.borrow().clone()).or_else(|| folder().map(Path::to_path_buf));
    #[cfg(not(test))]
    let run = folder().map(Path::to_path_buf);
    let Some(run) = run else { return };
    if !dir.starts_with(&run) {
        let msg = format!("a test run in {} reached {}: stopped before opening it", run.display(), dir.display());
        #[cfg(test)]
        panic!("{msg}");
        #[cfg(not(test))]
        {
            eprintln!("learning-skills-app: {msg}");
            std::process::abort();
        }
    }
}

/// The folder asked for, from the variable or `--sandbox <folder>` (the
/// flag wins), checked: absolute, and neither the real data folder `real`
/// nor inside it nor holding it. None: not a throwaway run.
pub fn resolve(var: Option<&str>, args: &[String], real: &Path) -> Result<Option<PathBuf>, String> {
    let flag = args.iter().position(|a| a == "--sandbox").map(|i| args.get(i + 1).cloned().ok_or("--sandbox needs a folder"));
    let asked = match flag {
        Some(f) => Some(f?),
        None => var.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string),
    };
    let Some(asked) = asked else { return Ok(None) };
    let dir = PathBuf::from(&asked);
    if !dir.is_absolute() {
        return Err(format!("the test folder must be a full path: {asked}"));
    }
    // Compared as they resolve on disk (a link to the real folder is it),
    // a folder not made yet by its nearest parent that is.
    let canon = |p: &Path| {
        let mut rest = Vec::new();
        let mut at = p.to_path_buf();
        loop {
            if let Ok(c) = at.canonicalize() {
                return rest.iter().rev().fold(c, |c, part: &std::ffi::OsString| c.join(part));
            }
            match (at.file_name().map(|n| n.to_os_string()), at.parent()) {
                (Some(name), Some(parent)) => {
                    rest.push(name);
                    at = parent.to_path_buf();
                }
                _ => return p.to_path_buf(),
            }
        }
    };
    let (d, r) = (canon(&dir), canon(real));
    if d == r || d.starts_with(&r) || r.starts_with(&d) {
        return Err(format!("refusing {}: that is (or holds) the real library's folder", dir.display()));
    }
    Ok(Some(dir))
}

/// The bundle ID of the test copy that runs as `exe`, if it is one: in an
/// app (`…/Contents/MacOS/…`) that isn't Robora itself. `id`: what macOS
/// says the app's ID is. Not one: Robora, and a plain binary (`cargo run`).
pub fn test_copy(exe: &Path, id: Option<&str>) -> Result<Option<String>, String> {
    let named = |p: Option<&Path>, n: &str| p.and_then(Path::file_name).is_some_and(|f| f == n);
    let in_app = named(exe.parent(), "MacOS") && named(exe.parent().and_then(Path::parent), "Contents");
    match id {
        _ if !in_app => Ok(None),
        Some(crate::APP_ID) => Ok(None),
        // It becomes a folder's name.
        Some(id) if !id.starts_with('.') && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) => Ok(Some(id.into())),
        _ => Err(format!("{} is no Robora, and its bundle ID can't be used: {id:?}", exe.display())),
    }
}

/// Where the test copy `id` keeps its own library: next to the real one's
/// folder, never in it.
pub fn copys_folder(id: &str, real: &Path) -> Result<PathBuf, String> {
    let dir = real.parent().ok_or("no folder for a test copy")?.join("Robora test copies").join(id);
    resolve(Some(&dir.to_string_lossy()), &[], real)?.ok_or_else(|| "no folder for a test copy".into())
}

/// The made-up library a test copy brings (`Contents/Resources/test-library`:
/// `library.db`, and the files of `audio/` and `assets/`), once.
pub fn seed_copy(from: &Path, dir: &Path) -> Result<(), String> {
    if !from.join("library.db").is_file() || dir.join("library.db").exists() {
        return Ok(());
    }
    for part in ["audio", "assets"] {
        let Ok(files) = std::fs::read_dir(from.join(part)) else { continue };
        std::fs::create_dir_all(dir.join(part)).map_err(|e| e.to_string())?;
        for f in files.flatten().filter(|f| f.path().is_file()) {
            std::fs::copy(f.path(), dir.join(part).join(f.file_name())).map_err(|e| e.to_string())?;
        }
    }
    seed_into(&from.join("library.db"), dir)
}

/// The bundle ID of the app `exe` (its own path, no link) is in.
fn bundle_id(exe: &Path) -> Option<String> {
    let app = exe.ancestors().nth(3)?;
    #[cfg(target_os = "macos")]
    return {
        use objc2_foundation::{NSBundle, NSString};
        NSBundle::bundleWithPath(&NSString::from_str(app.to_str()?))?.bundleIdentifier().map(|s| s.to_string())
    };
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
    }
}

/// The folder this run keeps to, if it's a throwaway one: the one asked
/// for, or a test copy's own.
fn choose(args: &[String], real: &Path) -> Result<Option<PathBuf>, String> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).map_err(|e| format!("can't tell which app this is: {e}"))?;
    let copy = test_copy(&exe, bundle_id(&exe).as_deref())?;
    let asked = resolve(std::env::var(VAR).ok().as_deref(), args, real)?;
    let (None, Some(id)) = (&asked, copy) else { return Ok(asked) };
    let dir = copys_folder(&id, real)?;
    // `sandbox-run.sh` refuses a binary without this line in it.
    eprintln!("learning-skills-app: a test copy keeps to its own notes");
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    if let Some(contents) = exe.parent().and_then(Path::parent) {
        seed_copy(&contents.join("Resources/test-library"), &dir)?;
    }
    Ok(Some(dir))
}

/// At launch, before anything opens the library: read the switch, make
/// the folder, and seed it if asked. A bad folder ends the run with a
/// message.
pub fn init(real: &Path) {
    let args: Vec<String> = std::env::args().collect();
    let dir = match choose(&args, real) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("learning-skills-app: {e}");
            std::process::exit(2);
        }
    };
    if let Some(dir) = &dir {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("learning-skills-app: can't make the test folder {}: {e}", dir.display());
            std::process::exit(2);
        }
        if let Some(seed) = args.iter().position(|a| a == "--sandbox-seed").and_then(|i| args.get(i + 1))
            && let Err(e) = seed_into(Path::new(seed), dir)
        {
            eprintln!("learning-skills-app: can't seed the test folder: {e}");
            std::process::exit(2);
        }
        if let Err(e) = light_unless_set(dir) {
            eprintln!("learning-skills-app: can't set the test run's look: {e}");
        }
        eprintln!("learning-skills-app: a test run in {}", dir.display());
    }
    let _ = FOLDER.set(dir);
}

/// The library at `seed`, copied into `dir` as SQLite's backup does (safe
/// on a live library; the source is only read), with the hub off. An
/// existing library there is kept.
pub fn seed_into(seed: &Path, dir: &Path) -> Result<(), String> {
    use rusqlite::{Connection, OpenFlags};
    let to = dir.join("library.db");
    if to.exists() {
        return Ok(());
    }
    let src = Connection::open_with_flags(seed, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| e.to_string())?;
    // Whole, or not there: one cut off halfway is made again.
    let part = dir.join("library.db.partial");
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("library.db.partial{end}")));
    }
    let mut dst = Connection::open(&part).map_err(|e| e.to_string())?;
    {
        let backup = rusqlite::backup::Backup::new(&src, &mut dst).map_err(|e| e.to_string())?;
        backup.run_to_completion(256, std::time::Duration::from_millis(0), None).map_err(|e| e.to_string())?;
    }
    dst.execute(
        "INSERT INTO meta(key, value) VALUES ('hub.on', '0') ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )
    .map_err(|e| e.to_string())?;
    // Closed first: what's in its log goes into it.
    dst.close().map_err(|(_, e)| e.to_string())?;
    std::fs::rename(&part, &to).map_err(|e| e.to_string())
}

/// A throwaway run starts light (the owner, 2026-12-22): its library gets
/// `appearance = light` unless it has `light` or `dark` of its own (a
/// seed's, or one set in an earlier run); a seed's `system` turns light.
/// Never the real library: only `dir`.
pub fn light_unless_set(dir: &Path) -> Result<(), String> {
    let conn = learning_skills_store::open_at(&dir.join("library.db")).map_err(|e| e.to_string())?;
    // Only a chosen `light` or `dark` is kept: `system` is dark on his Mac.
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('appearance', 'light')
         ON CONFLICT(key) DO UPDATE SET value = 'light' WHERE value NOT IN ('light', 'dark')",
        [],
    )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The window title: " — test" at the end in a throwaway run.
pub fn title(base: &str) -> String {
    if on() { format!("{base} \u{2014} test") } else { base.to_string() }
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
