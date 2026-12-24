//! No struct that derives `Debug` holds a secret or an address by a
//! field's name: a derived debug form prints every field, so one in a
//! panic or a log line would print the token, the code or the address
//! (2026-12-23: ten did). A struct that holds one writes its own `Debug`
//! that leaves it out. The few that are fine as they are are listed
//! below, each with why.
//!
//! It reads the sources of every crate and of the desktop app (`src/`),
//! leaving out test files. Fields are matched by name only, so a tuple
//! struct or an enum's variant isn't seen: the reviewer still looks at
//! those.

use std::path::{Path, PathBuf};

/// Field names that hold a secret or personal data.
fn is_secret(field: &str) -> bool {
    matches!(field, "token" | "secret" | "code" | "password" | "email" | "api_key" | "refresh_token" | "id_token")
        || field.ends_with("_token")
        || field.ends_with("_hash")
        || field.ends_with("_secret")
        || field.ends_with("_email")
}

/// (file, type, field): reviewed, fine to print, and why.
const FINE: &[(&str, &str, &str, &str)] = &[
    ("crates/server/src/google.rs", "GoogleUrls", "token", "the token endpoint's URL, not a token"),
    ("crates/core/src/text.rs", "Marks", "code", "whether a run is inline code"),
    ("crates/engine/src/lib.rs", "Run", "code", "whether a run is inline code"),
    ("crates/ffi/src/lib.rs", "Run", "code", "whether a run is inline code"),
    ("crates/store/src/log.rs", "NoteSync", "body_hash", "a hash of the note's own text, to see a change; no secret behind it"),
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "tests" && name != "target" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && !name.ends_with("_tests.rs") && name != "testing.rs" {
            out.push(p);
        }
    }
}

/// Each struct with a derived `Debug` in `text`: its name and its fields'
/// names. Lines from a `#[cfg(test)]` module written out here (`mod x {`)
/// on are left out; one declared (`mod x;`), whose lines are elsewhere,
/// doesn't end the file.
fn derived_debug_structs(text: &str) -> Vec<(String, Vec<String>)> {
    let mut end = text.len();
    let mut from = 0;
    while let Some(i) = text[from..].find("#[cfg(test)]\nmod ").map(|i| i + from) {
        let line = text[i..].lines().nth(1).unwrap_or("");
        if line.trim_end().ends_with('{') {
            end = i;
            break;
        }
        from = i + 1;
    }
    let text = &text[..end];
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        if l.starts_with("#[derive(") && l.contains("Debug") {
            // The item after the attributes and doc comments.
            let mut j = i + 1;
            while j < lines.len() && (lines[j].trim().starts_with("#[") || lines[j].trim().starts_with("///")) {
                j += 1;
            }
            let item = lines.get(j).map(|s| s.trim()).unwrap_or("");
            let rest = item.trim_start_matches("pub(crate) ").trim_start_matches("pub ");
            if let Some(after) = rest.strip_prefix("struct ")
                && item.ends_with('{')
            {
                let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                let mut fields = Vec::new();
                let mut k = j + 1;
                let mut depth = 1i32;
                while k < lines.len() && depth > 0 {
                    let f = lines[k].trim();
                    if depth == 1 && !f.starts_with("//") && !f.starts_with("#[") {
                        let f = f.trim_start_matches("pub(crate) ").trim_start_matches("pub ");
                        if let Some((field, _)) = f.split_once(':') {
                            let field = field.trim();
                            if !field.is_empty() && field.chars().all(|c| c.is_alphanumeric() || c == '_') {
                                fields.push(field.to_string());
                            }
                        }
                    }
                    depth += f.matches('{').count() as i32 - f.matches('}').count() as i32;
                    k += 1;
                }
                out.push((name, fields));
                i = k;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[test]
fn no_struct_with_a_derived_debug_holds_a_secret_or_an_address() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    for c in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        sources(&c.path().join("src"), &mut files);
    }
    assert!(files.len() > 50, "the sources were found: {}", files.len());
    let mut found = Vec::new();
    let mut seen_fine = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(f).unwrap();
        for (name, fields) in derived_debug_structs(&text) {
            for field in fields.iter().filter(|f| is_secret(f)) {
                match FINE.iter().find(|(file, ty, fl, _)| *file == rel && *ty == name && fl == field) {
                    Some(fine) => seen_fine.push(*fine),
                    None => found.push(format!("{rel}: {name}.{field}")),
                }
            }
        }
    }
    assert!(found.is_empty(), "a derived Debug would print these; write one that leaves them out, or list it in FINE with why:\n{}", found.join("\n"));
    for fine in FINE {
        // The public repository leaves the closed crates out: an entry in a
        // crate that isn't here has nothing to be checked against.
        let its_crate: PathBuf = Path::new(fine.0).components().take(2).collect();
        if fine.0.starts_with("crates/") && !root.join(its_crate).exists() {
            continue;
        }
        assert!(seen_fine.contains(fine), "listed as fine but not there any more (take it off the list): {fine:?}");
    }
}

#[test]
fn the_scan_sees_a_secret_in_a_derived_debug() {
    let text = "#[derive(Clone, Debug, PartialEq)]\n/// A doc.\npub struct Leaky {\n    pub hub_id: String,\n    /// The secret.\n    pub token: String,\n    nested: Inner { a: u8 },\n    pub user_email: Option<String>,\n}\n\n#[derive(Clone)]\npub struct Hidden {\n    pub token: String,\n}\n";
    let found = derived_debug_structs(text);
    assert_eq!(found.len(), 1, "{found:?}");
    let (name, fields) = &found[0];
    assert_eq!(name, "Leaky");
    assert_eq!(fields.iter().filter(|f| is_secret(f)).collect::<Vec<_>>(), ["token", "user_email"]);
}
