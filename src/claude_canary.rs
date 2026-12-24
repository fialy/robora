//! `--print-claude-args <prompt>` (claude-bare-ready.md, the canary): the
//! command a typed turn starts, printed for `scripts/claude-canary.sh`, so
//! the script runs exactly what the app runs and nobody copies it by hand.
//! One word per line, ready for `env`: `-u NAME` for each variable the
//! run drops, then Claude Code's path, then its arguments. Only in a
//! throwaway run (`LSKILLS_SANDBOX`), whose folder holds the MCP config
//! and the library the tools see.

use std::path::Path;

/// The flag.
pub const FLAG: &str = "--print-claude-args";

/// `cmd` as `env` takes it: the variables it drops, the program, the
/// arguments. None of them may hold a line break.
pub(crate) fn command_lines(cmd: &std::process::Command) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for (name, value) in cmd.get_envs() {
        if value.is_none() {
            lines.push("-u".to_string());
            lines.push(name.to_string_lossy().into_owned());
        }
    }
    lines.push(cmd.get_program().to_string_lossy().into_owned());
    lines.extend(cmd.get_args().map(|a| a.to_string_lossy().into_owned()));
    match lines.iter().find(|l| l.contains('\n') || l.contains('\r')) {
        Some(l) => Err(format!("a line break in {l:?}: it can't be printed one per line")),
        None => Ok(lines),
    }
}

/// The lines for a typed turn in the throwaway folder `sandbox` with
/// Claude Code at `claude`, the MCP config written there first.
pub(crate) fn lines_for(sandbox: Option<&Path>, claude: Option<&Path>, prompt: &str) -> Result<Vec<String>, String> {
    let dir = sandbox.ok_or("only in a test run: set LSKILLS_SANDBOX to a throwaway folder")?;
    let claude = claude.ok_or_else(crate::claude_bin::not_found_message)?;
    crate::persistence::write_mcp_config();
    let cmd = crate::chat::claude_command(claude, prompt, &crate::persistence::mcp_config_path(), dir, crate::web_pages::Web::Off);
    command_lines(&cmd)
}

/// Prints them and exits: 0, or 2 with the reason.
pub fn run(args: &[String]) -> ! {
    let prompt = args.iter().position(|a| a == FLAG).and_then(|i| args.get(i + 1));
    let Some(prompt) = prompt else {
        eprintln!("{FLAG} needs the prompt");
        std::process::exit(2);
    };
    match lines_for(crate::sandbox::folder(), crate::claude_bin::find().as_deref(), prompt) {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("{FLAG}: {e}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
#[path = "claude_canary_tests.rs"]
mod tests;
