//! 2c (a): the app started as the SVG helper opens nothing of the
//! person's. Started with a home, a throwaway folder and `--sandbox` that
//! would all be created by the app, it answers and nothing is created.

use learning_skills_pictures::helper::HELPER_ARG;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

#[test]
fn the_app_as_the_helper_creates_nothing() {
    let root = std::env::temp_dir().join(format!("lsk-svg-helper-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_learning-skills-app"))
        .args([HELPER_ARG, "--sandbox"])
        .arg(root.join("flag"))
        .env_clear()
        .env("HOME", &root)
        .env("LSKILLS_SANDBOX", root.join("var"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"/>"#;
    let mut req = vec![b'S'];
    req.extend_from_slice(&0u32.to_le_bytes());
    req.extend_from_slice(&(svg.len() as u32).to_le_bytes());
    req.extend_from_slice(svg);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&req).unwrap();
    drop(stdin);
    let mut out = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    assert!(child.wait().unwrap().success());
    let mut want = b"LSKSVG1\nK".to_vec();
    want.extend_from_slice(&30u32.to_le_bytes());
    want.extend_from_slice(&10u32.to_le_bytes());
    assert_eq!(out, want, "it answered as the helper");
    let made: Vec<_> = walk(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(made.is_empty(), "created: {made:?}");
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        out.push(e.path());
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        }
    }
    out
}
