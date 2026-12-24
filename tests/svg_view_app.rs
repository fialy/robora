//! 2c (c2), end to end: the app as the AI's tool server (`--mcp-server`)
//! on a throwaway library, the app itself not running. `view_image` on a
//! note whose SVG crashes any reader is a plain error for the AI; the
//! tool server stays up, and a good drawing after it is shown.

use learning_skills_core::{Library, format::markdown::from_markdown};
use learning_skills_store::{library_io::save_changes_in, open_at};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// Three clip paths in a circle: usvg follows them for ever and
/// overflows any stack.
fn circle() -> String {
    let mut b = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs>"#);
    for i in 0..3 {
        b += &format!(r#"<clipPath id="a{i}"><rect width="10" height="10" clip-path="url(#a{})"/></clipPath>"#, (i + 1) % 3);
    }
    b + r#"</defs><rect width="50" height="50" clip-path="url(#a0)"/></svg>"#
}

const GOOD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;

#[test]
fn view_image_of_an_svg_that_crashes_readers_is_an_error_and_the_app_stays_up() {
    let root = std::env::temp_dir().join(format!("lsk-svg-view-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let var = root.join("var");
    std::fs::create_dir_all(var.join("assets")).unwrap();
    std::fs::write(var.join("assets/0badbadbad01.svg"), circle()).unwrap();
    std::fs::write(var.join("assets/0600d600d601.svg"), GOOD).unwrap();
    let (bad, good) = {
        let conn = open_at(&var.join("library.db")).unwrap();
        let mut lib = Library::new();
        let bad = lib.add_for_tests("SYNC TEST deep drawing", None);
        lib.get_mut(bad).unwrap().blocks = from_markdown("![](0badbadbad01.svg)");
        lib.mark_dirty(bad);
        let good = lib.add_for_tests("SYNC TEST good drawing", None);
        lib.get_mut(good).unwrap().blocks = from_markdown("![](0600d600d601.svg)");
        lib.mark_dirty(good);
        save_changes_in(&conn, &mut lib, 1).unwrap();
        (bad, good)
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_learning-skills-app"))
        .arg("--mcp-server")
        .env_clear()
        .env("HOME", &root)
        .env("LSKILLS_SANDBOX", &var)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut call = |id: u64, note: u64| -> Option<Value> {
        let m = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "view_image", "arguments": { "id_or_slug": note.to_string() } } });
        writeln!(stdin, "{m}").ok()?;
        stdin.flush().ok()?;
        let mut line = String::new();
        (out.read_line(&mut line).ok()? > 0).then(|| serde_json::from_str(&line).unwrap())
    };
    let r = call(1, bad.0);
    let r2 = call(2, good.0);
    drop(call);
    drop(stdin);
    let status = child.wait().unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let r = r.unwrap_or_else(|| panic!("no reply: the tool server ended ({status:?})"));
    let text = r.to_string();
    assert!(text.contains("can't be shown"), "{text}");
    assert!(!text.contains("\"image\""), "nothing undrawn passed on: {text}");
    let r2 = r2.expect("the tool server is still up for the next call");
    let parts = r2["result"]["content"].as_array().unwrap();
    assert!(parts.iter().any(|p| p["type"] == "image" && p["mimeType"] == "image/png"), "{r2}");
    assert!(status.success(), "{status:?}");
}
