//! The licence a public repository carries (`docs/parked/design/
//! open-source.md`): GPL-3's own text in `LICENSE`, and the licence
//! declared by the Mac app and each public crate, and by no closed one.

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// The crates the Mac app is built from: public with it.
const PUBLIC: [&str; 15] = ["core", "store", "sync", "hub", "net", "engine", "packs", "pictures", "requests", "agent", "speech", "camera", "pdf", "video", "lesson"];
/// The iPhone's bridge, the server and the paused Neovim module: closed.
const CLOSED: [&str; 4] = ["ffi", "uniffi-bindgen", "server", "nvim"];

fn read(path: &str) -> String {
    std::fs::read_to_string(format!("{ROOT}/{path}")).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The `license…` lines of a manifest's `[package]` table.
fn licence_lines(manifest: &str) -> Vec<String> {
    let mut in_package = false;
    let mut found = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package && line.starts_with("license") {
            found.push(line.to_string());
        }
    }
    found
}

#[test]
fn the_licence_file_is_gpl_3s_own_text() {
    let text = read("LICENSE");
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    assert_eq!(lines.next(), Some("GNU GENERAL PUBLIC LICENSE"));
    assert_eq!(lines.next(), Some("Version 3, 29 June 2007"));
    // Whole, to its last section and the closing words: nothing cut from
    // the middle either.
    assert_eq!(text.len(), 35149, "the length of GNU's gpl-3.0.txt");
    assert!(text.contains("END OF TERMS AND CONDITIONS"));
    assert!(text.contains("How to Apply These Terms to Your New Programs"));
    assert!(text.trim_end().ends_with("<https://www.gnu.org/licenses/why-not-lgpl.html>."));
}

#[test]
fn the_licence_is_named_once_and_every_public_crate_takes_it() {
    let root = read("Cargo.toml");
    let named: Vec<&str> = root.lines().map(str::trim).filter(|l| l.starts_with("license =")).collect();
    assert_eq!(named, ["license = \"GPL-3.0-or-later\""], "one place to change it: [workspace.package]");
    let at = root.find("[workspace.package]").expect("[workspace.package]");
    assert!(root[at..].lines().nth(1).is_some_and(|l| l.trim() == named[0]), "it sits in [workspace.package]");
    assert_eq!(licence_lines(&root), ["license.workspace = true"], "the Mac app");
    for c in PUBLIC {
        assert_eq!(licence_lines(&read(&format!("crates/{c}/Cargo.toml"))), ["license.workspace = true"], "crates/{c}");
    }
}

#[test]
fn no_closed_crate_declares_a_licence() {
    // The public repository leaves the closed crates out: one that isn't
    // here declares nothing.
    for c in CLOSED {
        let path = format!("crates/{c}/Cargo.toml");
        if std::path::Path::new(&format!("{ROOT}/{path}")).exists() {
            assert!(licence_lines(&read(&path)).is_empty(), "crates/{c}");
        }
    }
}

#[test]
fn every_crate_is_on_one_side_of_the_line() {
    let mut all: Vec<String> = std::fs::read_dir(format!("{ROOT}/crates")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    all.sort();
    for c in &all {
        assert!(PUBLIC.contains(&c.as_str()) || CLOSED.contains(&c.as_str()), "crates/{c}: a new crate is put on the public or the closed list");
    }
    // Every public crate is here; the closed ones may be left out.
    for c in PUBLIC {
        assert!(all.iter().any(|a| a == c), "crates/{c} is missing");
    }
}
