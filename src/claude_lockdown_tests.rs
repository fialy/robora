//! Claude Code, wherever the app starts it, gets only the app's own MCP
//! server and no built-in tools (before-sharing.md: "only our MCP
//! server"). Without `--strict-mcp-config` it also loads the person's
//! other MCP servers and claude.ai connectors (their Gmail, Calendar,
//! Notion, Drive): measured in docs/design/agent-speed.md.

use crate::web_pages::Web;
use std::ffi::OsStr;
use std::path::Path;

fn args(cmd: &std::process::Command) -> Vec<String> {
    cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// `--strict-mcp-config`, `--mcp-config <ours>`, `--tools ""` and our own
/// tools allowed, each once.
fn assert_locked_down(cmd: &std::process::Command, mcp: &Path, what: &str) {
    let a = args(cmd);
    assert_eq!(a.iter().filter(|x| *x == "--strict-mcp-config").count(), 1, "{what}: --strict-mcp-config: {a:?}");
    let i = a.iter().position(|x| x == "--mcp-config").unwrap_or_else(|| panic!("{what}: --mcp-config: {a:?}"));
    assert_eq!(a.get(i + 1).map(String::as_str), Some(mcp.to_str().unwrap()), "{what}: our config, and only it");
    assert_eq!(a.iter().filter(|x| *x == "--mcp-config").count(), 1, "{what}: one config");
    let t = a.iter().position(|x| x == "--tools").unwrap_or_else(|| panic!("{what}: --tools: {a:?}"));
    assert_eq!(a.get(t + 1).map(String::as_str), Some(""), "{what}: no built-in tools");
    // Our server's tools are allowed, and nothing else: without this,
    // Claude Code refuses every one of them on a Mac whose own settings
    // don't have `defaultMode: auto`.
    let allowed: Vec<usize> = (0..a.len()).filter(|&i| a[i].to_ascii_lowercase().starts_with("--allowed")).collect();
    assert_eq!(allowed.iter().map(|&i| a[i].as_str()).collect::<Vec<_>>(), ["--allowedTools=mcp__learning-skills-app"], "{what}: {a:?}");
    // The option takes a list: nothing after it may read as another tool.
    let after = &a[allowed[0] + 1..];
    assert!(after.is_empty(), "{what}: nothing follows: {after:?}");
    // None of the person's settings files, hooks or commands; nothing
    // skips the questions.
    assert_eq!(once(&a, "--setting-sources", what), "", "{what}: no settings files");
    assert_eq!(a.iter().filter(|x| *x == "--disable-slash-commands").count(), 1, "{what}: {a:?}");
    assert!(!a.iter().any(|x| x.starts_with("--dangerously-skip-permissions") || x == "--bare"), "{what}: {a:?}");
    assert_shut_to_other_sessions(&a, what);
}

/// The value after `flag`, which must appear exactly once.
fn once<'a>(a: &'a [String], flag: &str, what: &str) -> &'a str {
    assert_eq!(a.iter().filter(|x| *x == flag).count(), 1, "{what}: one {flag}: {a:?}");
    let i = a.iter().position(|x| x == flag).unwrap();
    a.get(i + 1).map(String::as_str).unwrap_or_else(|| panic!("{what}: {flag} has no value"))
}

/// The settings a run is given, parsed.
fn settings(a: &[String], what: &str) -> serde_json::Value {
    let s = once(a, "--settings", what);
    serde_json::from_str(s).unwrap_or_else(|e| panic!("{what}: --settings isn't JSON ({e}): {s}"))
}

/// Another Claude session on the Mac can't put words into the turn, and
/// the turn can't list or message them (code.claude.com/docs/en/
/// cross-session-messaging: a `claude -p` run binds an inbox like any
/// session). Its own mode decides nothing: the person's `auto` or
/// `bypassPermissions` never answers for the app.
fn assert_shut_to_other_sessions(a: &[String], what: &str) {
    let v = settings(a, what);
    assert_eq!(v["crossSessionInbound"], "refuse", "{what}: {v}");
    let deny: Vec<&str> = v["permissions"]["deny"].as_array().map(|d| d.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    for tool in ["SendMessage", "ListAgents"] {
        assert!(deny.contains(&tool), "{what}: {tool} not denied: {v}");
    }
    assert_eq!(once(a, "--name", what), "Robora AI (in-app)");
}

/// The same for the typed turn and Live: the permission mode is said,
/// and with web search on the app's own question tool answers. Off,
/// none is named: our `approve` isn't listed then (`mcp::listed`), and
/// a prompt tool that isn't fails every call, allowed ones too.
fn assert_mode_is_ours(a: &[String], web: Web, what: &str) {
    assert_eq!(once(a, "--permission-mode", what), "default");
    if web.is_on() {
        assert_eq!(once(a, "--permission-prompt-tool", what), "mcp__learning-skills-app__approve");
    } else {
        assert!(!a.iter().any(|x| x == "--permission-prompt-tool"), "{what}: a prompt tool with web off: {a:?}");
    }
}

/// Every way the app starts Claude Code, web off, on and asked about,
/// fresh and resumed: shut to other sessions, our mode, and the web's
/// rules exactly as they were.
#[test]
fn every_run_is_shut_to_other_sessions() {
    let _dir = crate::persistence::TestDir::new("lockdown-every-run");
    let mcp = Path::new("/tmp/lsk-test/mcp.json");
    for web in [Web::Off, Web::Ask, Web::On] {
        let mut runs = vec![("live", args(&crate::live::live_command(Path::new("/bin/claude"), mcp, web)))];
        runs.push(("typed", args(&crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, Path::new("/tmp"), web))));
        for (what, a) in runs {
            let what = format!("{what} {web:?}");
            assert_shut_to_other_sessions(&a, &what);
            assert_mode_is_ours(&a, web, &what);
            // The web's rules, unchanged: the same allow and ask, and its
            // deny kept beside ours.
            let v = settings(&a, &what);
            let rules = match web {
                Web::Off => serde_json::json!({ "permissions": {} }),
                Web::Ask => serde_json::from_str(super::WEB_SETTINGS_ASK).unwrap(),
                Web::On => serde_json::from_str(super::WEB_SETTINGS).unwrap(),
            };
            for k in ["allow", "ask"] {
                assert_eq!(v["permissions"][k], rules["permissions"][k], "{what}: {k}");
            }
            let deny = v["permissions"]["deny"].as_array().unwrap();
            for d in rules["permissions"]["deny"].as_array().cloned().unwrap_or_default() {
                assert!(deny.contains(&d), "{what}: lost {d}");
            }
            assert_eq!(deny.len(), 2 + rules["permissions"]["deny"].as_array().map_or(0, Vec::len), "{what}: {deny:?}");
            // The tools: none, or the web's two.
            assert_eq!(once(&a, "--tools", &what), if web.is_on() { "WebSearch,WebFetch" } else { "" });
        }
    }
    // The chat's name: no tools, no settings of his, but shut all the same.
    let a = args(&crate::chat_name::command(Path::new("/bin/claude"), "hi", Path::new("/tmp")));
    assert_shut_to_other_sessions(&a, "name");
}

#[test]
fn a_typed_turn_starts_claude_with_only_our_server() {
    let mcp = Path::new("/tmp/lsk-test/mcp.json");
    let cmd = crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, Path::new("/tmp/lsk-test"), Web::Off);
    assert_eq!(cmd.get_program(), OsStr::new("/bin/claude"));
    assert_locked_down(&cmd, mcp, "typed");
}

#[test]
fn live_starts_claude_with_only_our_server() {
    let _dir = crate::persistence::TestDir::new("lockdown-live");
    let mcp = Path::new("/tmp/lsk-test/mcp.json");
    let cmd = crate::live::live_command(Path::new("/bin/claude"), mcp, Web::Off);
    assert_locked_down(&cmd, mcp, "live");
    // In the app's own empty folder, not wherever the app was started
    // from, and not library.db's.
    assert_eq!(cmd.get_current_dir(), Some(crate::claude_bin::run_folder().as_path()));
}

/// With web search off, every argument, as it was before there was a
/// switch. With it on: the same, two built-in tools instead of none, and
/// the app asked about each page.
#[test]
fn the_web_switch_adds_two_tools_and_the_question() {
    let _dir = crate::persistence::TestDir::new("lockdown-web-switch");
    let mcp = Path::new("/tmp/m.json");
    let typed = |web| args(&crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, Path::new("/tmp"), web));
    let live = |web| args(&crate::live::live_command(Path::new("/bin/claude"), mcp, web));
    let ours = "--mcp-config /tmp/m.json --strict-mcp-config --tools";
    let mode = "--permission-mode default --permission-prompt-tool mcp__learning-skills-app__approve --name Robora AI (in-app) --setting-sources  --disable-slash-commands";
    let mode_off = "--permission-mode default --name Robora AI (in-app) --setting-sources  --disable-slash-commands";
    let off = format!("--settings {} {mode_off}", super::run_settings(Web::Off));
    let end = format!("{off} --allowedTools=mcp__learning-skills-app");
    let t = "-p hi --output-format stream-json --verbose --include-partial-messages --no-session-persistence";
    let l = "-p --input-format stream-json --output-format stream-json --verbose --no-session-persistence";
    // `--tools` is followed by an empty argument: two spaces.
    assert_eq!(typed(Web::Off).join(" "), format!("{t} {ours}  {end}"));
    assert_eq!(live(Web::Off).join(" "), format!("{l} {ours}  {end}"));
    let web = format!("WebSearch,WebFetch --settings {} {mode}", super::run_settings(Web::On));
    let end_web = "--allowedTools=mcp__learning-skills-app";
    assert_eq!(typed(Web::On).join(" "), format!("{t} {ours} {web} {end_web}"));
    assert_eq!(live(Web::On).join(" "), format!("{l} {ours} {web} {end_web}"));
    // "Ask before each web search": only the settings differ.
    let ask = format!("WebSearch,WebFetch --settings {} {mode}", super::run_settings(Web::Ask));
    assert_ne!(ask, web);
    assert_eq!(typed(Web::Ask).join(" "), format!("{t} {ours} {ask} {end_web}"));
    assert_eq!(live(Web::Ask).join(" "), format!("{l} {ours} {ask} {end_web}"));
    for s in [super::WEB_SETTINGS, super::WEB_SETTINGS_ASK] {
        assert!(serde_json::from_str::<serde_json::Value>(s).is_ok());
    }
}

/// `claude -p` reads a stdin that isn't a terminal before it starts (3 s
/// measured): a typed turn's is /dev/null, whatever the app was started
/// with.
#[test]
fn a_typed_turn_gives_claude_no_stdin() {
    let dir = std::env::temp_dir().join(format!("lsk-stdin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("claude");
    let out = dir.join("out");
    // Is its stdin the same file as /dev/null?
    std::fs::write(&fake, "#!/bin/sh\n[ \"$(stat -L -f '%d %i' /dev/stdin)\" = \"$(stat -L -f '%d %i' /dev/null)\" ] && echo null > \"$LSK_FAKE_OUT\" || echo other > \"$LSK_FAKE_OUT\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = crate::chat::claude_command(&fake, "hi", &dir.join("mcp.json"), &dir, Web::Off);
    // As if the app had a terminal or a pipe for its own stdin.
    let status = cmd.env("LSK_FAKE_OUT", &out).status().unwrap();
    assert!(status.success());
    assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "null");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The config it's given names one server: the app itself.
#[test]
fn our_mcp_config_names_only_the_app() {
    let _dir = crate::persistence::TestDir::new("mcp-config-only-ours");
    crate::persistence::write_mcp_config();
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(crate::persistence::mcp_config_path()).unwrap()).unwrap();
    let servers: Vec<&String> = v["mcpServers"].as_object().unwrap().keys().collect();
    assert_eq!(servers, ["learning-skills-app"]);
    assert_eq!(v["mcpServers"]["learning-skills-app"]["args"], serde_json::json!(["--mcp-server"]));
}

/// What a Claude Code session hands its children, naming that session
/// (seen in a session's own shell, 2026-12-22): none of it reaches a run
/// the app starts, so an app opened from such a terminal can't pass on
/// its socket, its token, or "you are nested".
const PARENT_SESSION: [&str; 12] = [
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

#[test]
fn no_run_inherits_a_parent_session() {
    let _dir = crate::persistence::TestDir::new("lockdown-env");
    let mcp = Path::new("/tmp/lsk-test/mcp.json");
    let cmds = [
        ("typed", crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, Path::new("/tmp"), Web::On)),
        ("live", crate::live::live_command(Path::new("/bin/claude"), mcp, Web::Off)),
        ("name", crate::chat_name::command(Path::new("/bin/claude"), "hi", Path::new("/tmp"))),
    ];
    for (what, cmd) in &cmds {
        let removed: Vec<String> = cmd.get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        for name in PARENT_SESSION {
            assert!(removed.iter().any(|r| r == name), "{what}: {name} passed on: {removed:?}");
        }
        // The person's own sign-in and API settings are theirs to give.
        assert!(!removed.iter().any(|r| r == "CLAUDE_CODE_OAUTH_TOKEN" || r.starts_with("ANTHROPIC_")), "{what}: {removed:?}");
    }
}

/// The prompt tool a run names is one its MCP server lists: with web
/// search off, on, and asked about. Claude Code 2.1.355 fails every tool
/// call of a run whose prompt tool isn't listed, allowed ones too.
#[test]
fn the_prompt_tool_named_is_one_the_server_lists() {
    let _dir = crate::persistence::TestDir::new("lockdown-prompt-tool");
    let mcp = Path::new("/tmp/lsk-test/mcp.json");
    for (on, ask) in [("0", "1"), ("1", "1"), ("1", "0")] {
        crate::persistence::write_meta(crate::web_pages::KEY, on);
        crate::persistence::write_meta(crate::web_pages::ASK_KEY, ask);
        let web = Web::now();
        let listed: Vec<String> = crate::mcp::listed().iter().filter_map(|t| t["name"].as_str().map(|n| format!("mcp__learning-skills-app__{n}"))).collect();
        for (what, a) in [
            ("typed", args(&crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, Path::new("/tmp"), web))),
            ("live", args(&crate::live::live_command(Path::new("/bin/claude"), mcp, web))),
        ] {
            if let Some(i) = a.iter().position(|x| x == "--permission-prompt-tool") {
                assert!(listed.contains(&a[i + 1]), "{what} {web:?}: names {} but the server lists {listed:?}", a[i + 1]);
            }
        }
    }
}

// ---- None of his own Claude Code setup (claude-own-settings-off.md) ----

/// The environment a run is given for `name`, if set.
fn env_of(cmd: &std::process::Command, name: &str) -> Option<String> {
    cmd.get_envs().find(|(k, _)| *k == OsStr::new(name)).and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
}

/// Every model turn, typed or Live, web on or off: no CLAUDE.md file of
/// his (user, project or auto memory) and no auto memory, by the two
/// documented switches (code.claude.com/docs/en/env-vars).
#[test]
fn no_claude_md_or_auto_memory_reaches_a_run() {
    let _dir = crate::persistence::TestDir::new("own-setup-env");
    let mcp = Path::new("/tmp/mcp.json");
    for web in [Web::Off, Web::Ask, Web::On] {
        let runs = [
            ("live", crate::live::live_command(Path::new("/bin/claude"), mcp, web)),
            ("typed", crate::chat::claude_command(Path::new("/bin/claude"), "hi", mcp, &crate::chat::turn_dir(), web)),
        ];
        for (what, cmd) in runs {
            assert_eq!(env_of(&cmd, "CLAUDE_CODE_DISABLE_CLAUDE_MDS").as_deref(), Some("1"), "{what} {web:?}");
            assert_eq!(env_of(&cmd, "CLAUDE_CODE_DISABLE_AUTO_MEMORY").as_deref(), Some("1"), "{what} {web:?}");
        }
    }
}

/// Both model turns run in the app's own folder for them, never the one
/// holding library.db (a project's CLAUDE.md and .claude/ are read from
/// the working folder), and it's emptied once per run of the app.
#[test]
fn a_run_works_in_an_empty_folder_of_its_own() {
    let dir = crate::persistence::TestDir::new("own-setup-cwd");
    let app = dir.0.clone();
    let own = crate::claude_bin::run_folder();
    assert_eq!(own.parent(), Some(app.as_path()), "inside the app's folder: {own:?}");
    assert_ne!(own, app, "not the folder holding library.db");
    assert!(own.is_dir() && std::fs::read_dir(&own).unwrap().next().is_none(), "made, and empty");
    let live = crate::live::live_command(Path::new("/bin/claude"), Path::new("/tmp/mcp.json"), Web::Off);
    assert_eq!(live.get_current_dir(), Some(own.as_path()), "Live");
    assert_eq!(crate::chat::turn_dir(), own, "a typed turn");
    // Something left in it (a project CLAUDE.md, a .claude/) is gone the
    // next time the app starts; within one run it's made once.
    std::fs::write(own.join("CLAUDE.md"), "always say BANANA").unwrap();
    std::fs::create_dir_all(own.join(".claude")).unwrap();
    assert_eq!(crate::claude_bin::run_folder(), own);
    crate::claude_bin::forget_run_folder_for_test();
    let again = crate::claude_bin::run_folder();
    assert!(std::fs::read_dir(&again).unwrap().next().is_none(), "emptied at the app's next start");
}

/// A link where the folder should be is removed, never followed: what it
/// points to is left alone.
#[test]
fn a_link_in_place_of_the_folder_is_removed_not_followed() {
    let dir = crate::persistence::TestDir::new("own-setup-link");
    let elsewhere = dir.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep.txt"), "mine").unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.0.join(crate::claude_bin::RUN_FOLDER)).unwrap();
    crate::claude_bin::forget_run_folder_for_test();
    let own = crate::claude_bin::run_folder();
    assert!(!std::fs::symlink_metadata(&own).unwrap().file_type().is_symlink(), "a real folder now");
    assert_eq!(std::fs::read_to_string(elsewhere.join("keep.txt")).unwrap(), "mine", "what the link pointed to is untouched");
}

/// With a turn running in the app's own empty folder (`run_folder`), the
/// note tools are still found: the config Claude Code is given, and the
/// helper it names, are absolute paths, so neither depends on the folder
/// the turn runs in (coordination's check for 1095).
#[test]
fn the_note_tools_are_found_from_the_run_folder() {
    let _dir = crate::persistence::TestDir::new("mcp-config-absolute");
    crate::persistence::write_mcp_config();
    let config = crate::persistence::mcp_config_path();
    assert!(config.is_absolute(), "{config:?}");
    let run = crate::claude_bin::run_folder();
    assert!(run.is_absolute() && !config.starts_with(&run), "the config isn't in the turn's folder: {config:?} {run:?}");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let helper = std::path::PathBuf::from(v["mcpServers"]["learning-skills-app"]["command"].as_str().unwrap());
    assert!(helper.is_absolute() && helper.is_file(), "the helper is this binary, by its full path: {helper:?}");
    assert_eq!(helper, std::env::current_exe().unwrap());
    let live = crate::live::live_command(Path::new("/bin/claude"), &config, Web::Off);
    assert_eq!(live.get_current_dir(), Some(run.as_path()));
    let a = args(&live);
    let i = a.iter().position(|x| x == "--mcp-config").unwrap();
    assert!(Path::new(&a[i + 1]).is_absolute(), "{a:?}");
}
