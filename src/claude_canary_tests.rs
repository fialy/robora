use super::*;
use crate::claude_bin::PARENT_SESSION_ENV;

/// What's printed is the typed turn's own command: every dropped variable,
/// then the program and every argument, in order.
#[test]
fn the_lines_are_the_typed_turns_command() {
    let dir = crate::persistence::TestDir::new("canary-lines");
    let sandbox = crate::persistence::app_dir();
    let claude = Path::new("/opt/fake/claude");
    let lines = lines_for(Some(&sandbox), Some(claude), "say OK").unwrap();
    let cmd = crate::chat::claude_command(claude, "say OK", &crate::persistence::mcp_config_path(), &sandbox, crate::web_pages::Web::Off);
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let at = lines.iter().position(|l| l == "/opt/fake/claude").expect("the program");
    assert_eq!(lines[at + 1..], args[..], "the arguments, as the app gives them");
    let dropped: Vec<&str> = lines[..at].chunks(2).map(|p| {
        assert_eq!(p[0], "-u");
        p[1].as_str()
    }).collect();
    for name in PARENT_SESSION_ENV {
        assert!(dropped.contains(&name), "{name} dropped");
    }
    assert!(args.windows(2).any(|w| w[0] == "--mcp-config"), "with our MCP config");
    assert!(crate::persistence::mcp_config_path().is_file(), "the MCP config is written for it");
    drop(dir);
}

/// Never outside a throwaway run; never without Claude Code.
#[test]
fn only_in_a_test_run_and_with_claude() {
    let _dir = crate::persistence::TestDir::new("canary-refuse");
    assert!(lines_for(None, Some(Path::new("/opt/fake/claude")), "x").unwrap_err().contains("LSKILLS_SANDBOX"));
    let sandbox = crate::persistence::app_dir();
    assert!(lines_for(Some(&sandbox), None, "x").is_err());
}

/// A line break would split an argument in two: refused, not printed.
#[test]
fn a_line_break_is_refused() {
    let _dir = crate::persistence::TestDir::new("canary-newline");
    let sandbox = crate::persistence::app_dir();
    assert!(lines_for(Some(&sandbox), Some(Path::new("/opt/fake/claude")), "two\nlines").is_err());
}
