//! A saved page's question to Claude (`page_window`), through the
//! person's own Claude Code: one answer, with nothing it could do. The
//! question is the page's, so it is never trusted: it goes in as text on
//! the program's input, never among its options.

use crate::chat::ChildHandle;
use learning_skills_lesson::{Refusal, value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MODEL: &str = "sonnet";
const SYSTEM: &str = "A web page asks one question for the person reading it, and a program reads your answer. Answer with exactly one JSON value, as the question describes it, and nothing before or after it.";

/// How long an answer may take.
const LIMIT: Duration = Duration::from_secs(120);
/// The longest answer read, in bytes.
const LONGEST: u64 = 256 * 1024;

/// `claude`, with no tool, no MCP server, none of the person's settings or
/// memory, no session kept, and shut to other sessions; in `dir`, an empty
/// folder.
fn command(claude: &Path, dir: &Path) -> Command {
    let mut settings = serde_json::json!({ "permissions": { "deny": ["Read"] } });
    crate::claude_bin::shut_to_other_sessions(&mut settings);
    let mut cmd = Command::new(claude);
    cmd.args(["-p", "--model", MODEL, "--system-prompt", SYSTEM])
        .args(["--tools", "", "--strict-mcp-config", "--setting-sources", ""])
        .args(["--disable-slash-commands", "--no-session-persistence", "--output-format", "json"])
        .args(["--settings", &settings.to_string(), "--name", crate::claude_bin::RUN_NAME])
        .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        // Without these it puts a file named in the question (`@path`) in
        // beside it, tools or none: the page would read the disk.
        .env("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1")
        .env("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1")
        .current_dir(dir);
    crate::claude_bin::without_parent_session(&mut cmd);
    cmd
}

/// Runs `cmd` on `prompt` for at most `limit`: the one JSON value in its
/// answer.
fn run(mut cmd: Command, prompt: &str, limit: Duration, handle: &ChildHandle) -> Result<serde_json::Value, Refusal> {
    use std::io::{Read as _, Write as _};
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = handle.start(&mut cmd).and_then(Result::ok).ok_or(Refusal::Failed)?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    // Both alongside, so a full pipe can't stall it.
    let prompt = prompt.to_string();
    std::thread::spawn(move || stdin.map(|mut i| i.write_all(prompt.as_bytes())));
    let read = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.map(|o| o.take(LONGEST).read_to_string(&mut s));
        s
    });
    let start = Instant::now();
    // Reaped through the handle, so its `kill` never signals a process
    // that has gone (`ChildHandle::reap`).
    let ok = loop {
        match handle.reap(&mut child) {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = handle.wait(&mut child);
                return Err(Refusal::Failed);
            }
        }
    };
    let said = read.join().map_err(|_| Refusal::Failed)?;
    told(&said, ok)
}

/// What Claude Code printed, as the answer or why there's none.
fn told(said: &str, ok: bool) -> Result<serde_json::Value, Refusal> {
    let v: serde_json::Value = serde_json::from_str(said.trim()).map_err(|_| Refusal::Failed)?;
    let text = v["result"].as_str().unwrap_or_default();
    if !ok || v["is_error"] == true {
        // The plan's limit, or too many at once.
        let limit = v["api_error_status"] == 429 || text.to_lowercase().contains("limit");
        return Err(if limit { Refusal::RateLimited } else { Refusal::Failed });
    }
    value(text).ok_or(Refusal::NoJson)
}

/// Asks. Slow: off the UI thread. (Never in tests.)
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn ask(prompt: &str, handle: &ChildHandle) -> Result<serde_json::Value, Refusal> {
    let claude = crate::claude_bin::find().ok_or(Refusal::Failed)?;
    run(command(&claude, &crate::claude_bin::run_folder()), prompt, LIMIT, handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_call_can_do_nothing_and_the_question_is_no_option() {
        let cmd = command(Path::new("/bin/claude"), Path::new("/tmp"));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let after = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].as_str());
        assert_eq!((after("--tools"), after("--setting-sources"), after("-p")), (Some(""), Some(""), Some("--model")), "no words follow -p");
        for flag in ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"] {
            assert!(args.iter().any(|a| a == flag), "{flag}");
        }
        for no in ["--mcp-config", "llowed", "--resume", "--continue", "Web", "bypass", "dangerously", "--add-dir"] {
            assert!(!args.iter().any(|a| a.contains(no)), "{no}: {args:?}");
        }
        let s: serde_json::Value = serde_json::from_str(after("--settings").unwrap()).unwrap();
        assert!(s["permissions"].get("allow").is_none() && s["permissions"].get("ask").is_none(), "{s}");
        assert!(s["permissions"]["deny"].as_array().unwrap().contains(&json!("Read")), "{s}");
        for on in ["CLAUDE_CODE_DISABLE_ATTACHMENTS", "CLAUDE_CODE_DISABLE_FILE_MENTIONS"] {
            assert!(cmd.get_envs().any(|(k, v)| k == on && v == Some("1".as_ref())), "a file named in the question is read without {on}");
        }
        let gone: Vec<_> = cmd.get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        assert!(crate::claude_bin::PARENT_SESSION_ENV.iter().all(|e| gone.iter().any(|g| g == e)));
    }

    fn go(script: &str, prompt: &str, limit: Duration) -> Result<serde_json::Value, Refusal> {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        run(c, prompt, limit, &ChildHandle::default())
    }

    /// Fakes of `claude`: a question that looks like an option, or a
    /// command, arrives as it is.
    #[test]
    fn a_question_arrives_as_text_and_the_answer_is_read() {
        let s = Duration::from_secs(5);
        let odd = "--tools=default $(touch /tmp/x) `id`";
        let same = r#"[ "$(cat)" = '--tools=default $(touch /tmp/x) `id`' ] && echo '{"is_error":false,"result":"{\"ok\":1}"}'"#;
        assert_eq!(go(same, odd, s), Ok(json!({"ok": 1})));
        // Longer than a pipe holds, and never read.
        assert_eq!(go(r#"echo '{"result":"[1]"}'"#, &"x".repeat(300_000), s), Ok(json!([1])));
        for (script, why) in [
            (r#"echo '{"is_error":false,"result":"No JSON here"}'"#, Refusal::NoJson),
            (r#"echo '{"is_error":true,"result":"Not logged in"}'; exit 1"#, Refusal::Failed),
            (r#"echo '{"is_error":true,"result":"You have hit your session limit"}'; exit 1"#, Refusal::RateLimited),
            (r#"echo '{"is_error":true,"api_error_status":429,"result":""}'"#, Refusal::RateLimited),
            ("echo what", Refusal::Failed),
            ("exit 1", Refusal::Failed),
        ] {
            assert_eq!(go(script, "q", s), Err(why), "{script}");
        }
    }

    #[test]
    fn one_that_hangs_is_ended_and_one_cancelled_never_starts() {
        let t = Instant::now();
        assert_eq!(go("exec sleep 30", "q", Duration::from_millis(200)), Err(Refusal::Failed));
        assert!(t.elapsed() < Duration::from_secs(5));
        let child = ChildHandle::default();
        child.kill();
        assert_eq!(run(Command::new("/bin/cat"), "q", LIMIT, &child), Err(Refusal::Failed));
    }
}
