//! Finding Claude Code when the app wasn't started from a shell.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsa-claude-bin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(dir: &Path, name: &str, body: &str, mode: u32) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p
}

#[test]
fn a_dock_launched_app_finds_claude_in_the_home_folder() {
    let home = scratch("home");
    let want = put(&home.join(".local/bin"), "claude", "#!/bin/sh\n", 0o755);
    // What an app opened from the Dock or Finder gets: no ~/.local/bin.
    let path = std::ffi::OsString::from("/usr/bin:/bin:/usr/sbin:/sbin");
    assert_eq!(find_in(Some(&path), Some(&home)), Some(want));
}

#[test]
fn the_path_comes_first_and_odd_entries_are_skipped() {
    let root = scratch("path");
    let home = root.join("home");
    put(&home.join(".local/bin"), "claude", "#!/bin/sh\n", 0o755);
    let first = put(&root.join("first"), "claude", "#!/bin/sh\n", 0o755);
    // Not executable, a folder named claude, an empty entry, a relative one:
    // none of these count.
    put(&root.join("noexec"), "claude", "#!/bin/sh\n", 0o644);
    std::fs::create_dir_all(root.join("dir/claude")).unwrap();
    let path = std::env::join_paths([
        root.join("noexec"),
        root.join("dir"),
        PathBuf::new(),
        PathBuf::from("relative/bin"),
        root.join("first"),
    ])
    .unwrap();
    assert_eq!(find_in(Some(&path), Some(&home)), Some(first));
}

#[test]
fn nothing_found_is_none() {
    let home = scratch("none");
    let path = std::ffi::OsString::from(home.join("empty"));
    assert_eq!(find_in(Some(&path), Some(&home)), None);
    assert_eq!(find_in(None, None).filter(|p| p.starts_with(&home)), None);
}

#[test]
fn a_login_shell_is_asked_last_and_its_answer_checked() {
    let root = scratch("shell");
    let claude = put(&root.join("somewhere"), "claude", "#!/bin/sh\n", 0o755);
    let shell = put(&root, "fake-shell", &format!("#!/bin/sh\necho '{}'\n", claude.display()), 0o755);
    assert_eq!(from_login_shell(&shell), Some(claude));

    // A shell that prints something that isn't an executable file.
    let liar = put(&root, "liar-shell", "#!/bin/sh\necho 'claude: aliased to whatever'\n", 0o755);
    assert_eq!(from_login_shell(&liar), None);
    let missing = put(&root, "missing-shell", "#!/bin/sh\nexit 1\n", 0o755);
    assert_eq!(from_login_shell(&missing), None);
}

#[test]
fn a_hanging_login_shell_gives_up() {
    let root = scratch("hang");
    let shell = put(&root, "slow-shell", "#!/bin/sh\nsleep 30\n", 0o755);
    let t = std::time::Instant::now();
    assert_eq!(from_login_shell(&shell), None);
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
}

#[test]
fn the_not_found_message_is_plain_and_has_the_link() {
    let m = not_found_message();
    assert!(m.contains("Claude Code isn't installed"), "{m}");
    assert!(m.contains("https://claude.com/claude-code"), "{m}");
    assert!(!m.contains("os error"), "{m}");
}
