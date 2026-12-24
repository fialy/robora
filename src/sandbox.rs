//! A throwaway run of the app (`throwaway-launch.md`): `LSKILLS_SANDBOX=<folder>`
//! (or `--sandbox <folder>`) keeps the library, `assets/` and the MCP
//! sockets in that folder, never starts the hub or Bonjour, uses its own
//! Keychain entry and no account server unless `LSKILLS_SERVER` names one,
//! and marks the window " — test". `HOME` stays the real one, so Claude
//! Code and Ollama are found. `--sandbox-seed <library>` copies a library
//! in first, with its hub off.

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

/// At launch, before anything opens the library: read the switch, make
/// the folder, and seed it if asked. A bad folder ends the run with a
/// message.
pub fn init(real: &Path) {
    let args: Vec<String> = std::env::args().collect();
    let dir = match resolve(std::env::var(VAR).ok().as_deref(), &args, real) {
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
    let mut dst = Connection::open(&to).map_err(|e| e.to_string())?;
    {
        let backup = rusqlite::backup::Backup::new(&src, &mut dst).map_err(|e| e.to_string())?;
        backup.run_to_completion(256, std::time::Duration::from_millis(0), None).map_err(|e| e.to_string())?;
    }
    dst.execute(
        "INSERT INTO meta(key, value) VALUES ('hub.on', '0') ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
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
