//! Finding the `claude` program (Claude Code).
//!
//! An app opened from the Dock or Finder gets launchd's PATH
//! (`/usr/bin:/bin:/usr/sbin:/sbin`), not the one your shell sets up, so
//! `Command::new("claude")` fails there even when Claude Code is
//! installed. This looks where a terminal would: the PATH, then the
//! places installers put it, then your login shell.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Where Claude Code's installers and the usual package managers put it,
/// relative to the home folder (the first three) or absolute.
const HOME_DIRS: [&str; 5] = [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin"];
const SYSTEM_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// How long the login shell may take to answer.
const SHELL_WAIT: Duration = Duration::from_secs(5);

/// The last one found, so the login shell is asked at most once while it
/// stays where it is.
static FOUND: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Claude Code's path, or `None` when it isn't installed (or can't be
/// found). Slow the first time when the login shell has to be asked: call
/// it off the UI thread.
pub fn find() -> Option<PathBuf> {
    if let Some(p) = FOUND.lock().ok().and_then(|f| f.clone())
        && is_program(&p)
    {
        return Some(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let found = find_in(std::env::var_os("PATH").as_deref(), home.as_deref()).or_else(|| {
        let shell = std::env::var_os("SHELL").map(PathBuf::from).unwrap_or_else(|| "/bin/zsh".into());
        from_login_shell(&shell)
    });
    if let Ok(mut f) = FOUND.lock() {
        f.clone_from(&found);
    }
    found
}

/// [`find`] without the login shell: fast enough for the UI thread.
pub fn find_quick() -> Option<PathBuf> {
    if let Some(p) = FOUND.lock().ok().and_then(|f| f.clone())
        && is_program(&p)
    {
        return Some(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    find_in(std::env::var_os("PATH").as_deref(), home.as_deref())
}

/// What the AI panel says when [`find`] comes back empty.
pub fn not_found_message() -> String {
    "Claude Code isn't installed, or this app can't find it. Install it from https://claude.com/claude-code, then send your message again."
        .into()
}

/// The PATH's folders first, then the usual install places. Only absolute
/// folders count, and only an executable file named `claude`.
pub(crate) fn find_in(path: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let from_path = path.into_iter().flat_map(std::env::split_paths);
    let from_home = home.into_iter().flat_map(|h| HOME_DIRS.iter().map(move |d| h.join(d)));
    let system = SYSTEM_DIRS.iter().map(PathBuf::from);
    from_path
        .chain(from_home)
        .chain(system)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("claude"))
        .find(|p| is_program(p))
}

/// Asks `shell` (as a login shell) where `claude` is. Gives up after
/// [`SHELL_WAIT`]; the answer must be an executable file.
pub(crate) fn from_login_shell(shell: &Path) -> Option<PathBuf> {
    let mut child = std::process::Command::new(shell)
        .args(["-ilc", "command -v claude"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < SHELL_WAIT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    // Interactive shells may print their own lines first: the answer is the last.
    let text = String::from_utf8_lossy(&out.stdout);
    let p = PathBuf::from(text.lines().rev().map(str::trim).find(|l| !l.is_empty())?);
    (p.is_absolute() && is_program(&p)).then_some(p)
}

/// An executable file (following links).
fn is_program(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Claude Code, as the app starts it, may use the app's own MCP server
/// and nothing else: no built-in tools (Bash, Read, Write…, which would
/// reach the SQLite file) and none of the person's other MCP servers or
/// claude.ai connectors (their mail, calendar and files), which it loads
/// unless `--strict-mcp-config` says otherwise.
///
/// Our own tools are allowed up front: nobody can answer `claude -p`'s
/// permission prompt, so without `defaultMode: auto` in the person's own
/// settings it refuses every one. What the AI may do is the app's to say
/// (the locks, the trust level, the delete card), behind these tools. One
/// argument, since the option takes a list; it stays last here.
///
/// With `web` (Settings, AI) it also gets two built-in tools, WebSearch and
/// WebFetch. Searches are allowed, or asked about too (`Web::Ask`); each
/// page is asked about, and our `approve` answers (`web_pages`).
/// No subagent reads pages for it: those would go around the question.
///
/// Every run, web or not, says `--permission-mode`, so the person's own
/// mode (`auto`, `bypassPermissions`) never answers for the app, and is
/// shut to the Mac's other Claude sessions (`shut_to_other_sessions`).
pub(crate) fn only_our_tools(cmd: &mut std::process::Command, mcp_config: &Path, web: crate::web_pages::Web) {
    without_parent_session(cmd);
    cmd.arg("--mcp-config").arg(mcp_config).arg("--strict-mcp-config").arg("--tools").arg(if web.is_on() { "WebSearch,WebFetch" } else { "" });
    cmd.arg("--settings").arg(run_settings(web));
    cmd.args(["--permission-mode", "default"]);
    // Our `approve` is listed only while web search is on (`mcp::listed`).
    // A prompt tool the server doesn't list fails every tool call, even an
    // allowed one (Claude Code 2.1.355), so with web off none is named:
    // our tools are allowed, and anything else is refused unasked.
    if web.is_on() {
        cmd.args(["--permission-prompt-tool", "mcp__learning-skills-app__approve"]);
    }
    cmd.args(["--name", RUN_NAME]);
    // None of the person's own settings files (their hooks among them) and
    // no slash commands, skills or custom commands: only what's said here.
    cmd.args(["--setting-sources", "", "--disable-slash-commands"]);
    // Nor his CLAUDE.md files (user, a project's, auto memory's) or auto
    // memory: `--setting-sources` covers settings files only. Both are
    // Claude Code's documented switches (code.claude.com/docs/en/env-vars),
    // and neither touches the sign-in (only `--bare` would).
    cmd.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1").env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");
    cmd.arg("--allowedTools=mcp__learning-skills-app");
}

/// The app's model turns' working folder, in its data folder.
pub(crate) const RUN_FOLDER: &str = "claude-cwd";

/// The folders `run_folder` has emptied in this run of the app.
static EMPTIED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Where a model turn (typed or Live) runs: `claude-cwd/` in the app's
/// data folder, never the folder holding library.db, since Claude Code
/// reads a project's CLAUDE.md and `.claude/` from its working folder.
/// Emptied the first time in each run of the app (a turn may be running
/// later, so not each time); a link in its place is removed, never
/// followed. The AI has no tool that writes files, so nothing of its
/// own lands there either.
pub(crate) fn run_folder() -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::persistence::app_dir().join(RUN_FOLDER);
    let mut done = EMPTIED.lock().unwrap_or_else(|e| e.into_inner());
    if !done.contains(&dir) {
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_dir() => {
                let _ = std::fs::remove_dir_all(&dir);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&dir);
            }
            Err(_) => {}
        }
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        done.push(dir.clone());
    }
    dir
}

/// Tests: as if the app had started again.
#[cfg(test)]
pub(crate) fn forget_run_folder_for_test() {
    EMPTIED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// What a Claude Code session hands its children, naming that session
/// (seen in a session's own shell). An app opened from a terminal where
/// Claude Code runs would pass these on: the parent's inbox socket and
/// token, its id, and that the run is nested. The person's own sign-in
/// and API settings (`CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_*`) stay.
pub(crate) const PARENT_SESSION_ENV: [&str; 12] = [
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
];

/// Drops `PARENT_SESSION_ENV` from what `cmd` inherits.
pub(crate) fn without_parent_session(cmd: &mut std::process::Command) {
    for name in PARENT_SESSION_ENV {
        cmd.env_remove(name);
    }
}

/// What the app's runs are called, if another session ever lists one.
pub(crate) const RUN_NAME: &str = "Robora AI (in-app)";

/// A run's one `--settings`: shut to other sessions, with the web's rules
/// when it's on. Claude Code gives a `claude -p` run an inbox like any
/// session's (code.claude.com/docs/en/cross-session-messaging), so another
/// Claude session on the Mac could put words into the turn between tool
/// calls, with the note tools allowed. `refuse` drops those; the denies
/// keep the turn from listing or messaging other sessions. A `--settings`
/// value wins over the person's own settings, and deny lists merge, so
/// nothing of theirs can turn these back on.
pub(crate) fn run_settings(web: crate::web_pages::Web) -> String {
    use crate::web_pages::Web;
    let mut v: serde_json::Value = match web {
        Web::Off => serde_json::json!({ "permissions": {} }),
        Web::Ask => serde_json::from_str(WEB_SETTINGS_ASK).expect("WEB_SETTINGS_ASK is JSON"),
        Web::On => serde_json::from_str(WEB_SETTINGS).expect("WEB_SETTINGS is JSON"),
    };
    shut_to_other_sessions(&mut v);
    v.to_string()
}

/// Adds the inbound refusal and the two denies to `settings`.
pub(crate) fn shut_to_other_sessions(settings: &mut serde_json::Value) {
    settings["crossSessionInbound"] = "refuse".into();
    let perms = &mut settings["permissions"];
    if !perms["deny"].is_array() {
        perms["deny"] = serde_json::json!([]);
    }
    let deny = perms["deny"].as_array_mut().expect("an array");
    for tool in ["SendMessage", "ListAgents"] {
        deny.push(tool.into());
    }
}

pub(crate) const WEB_SETTINGS_ASK: &str = r#"{"permissions":{"ask":["WebSearch","WebFetch"],"deny":["Agent(web-fetch)"]}}"#;
pub(crate) const WEB_SETTINGS: &str = r#"{"permissions":{"allow":["WebSearch"],"ask":["WebFetch"],"deny":["Agent(web-fetch)"]}}"#;

#[cfg(test)]
#[path = "claude_bin_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "claude_lockdown_tests.rs"]
mod lockdown_tests;
