//! What `THIRD_PARTY.md` must credit (2o): every icon in `assets/icons/`,
//! and each file adapted from Quiet.md, which also says so at its top.

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const QUIET_LINE: &str = "Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT";

/// The files with code adapted from Quiet.md (`before-sharing.md` §3).
const FROM_QUIET: [&str; 5] = [
    "crates/core/src/editor/vim.rs",
    "src/editor/vim.rs",
    "crates/core/src/editor/cells.rs",
    "src/editor/text.rs",
    "src/design/mod.rs",
];

fn third_party() -> String {
    std::fs::read_to_string(format!("{ROOT}/THIRD_PARTY.md")).unwrap()
}

#[test]
fn every_icon_is_credited() {
    let t = third_party();
    let mut missing = Vec::new();
    for e in std::fs::read_dir(format!("{ROOT}/assets/icons")).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().to_string();
        if name.ends_with(".svg") && !t.contains(&format!("`{name}`")) {
            missing.push(name);
        }
    }
    missing.sort();
    assert!(missing.is_empty(), "not in THIRD_PARTY.md: {missing:?}");
}

#[test]
fn the_files_from_quiet_md_say_so_and_are_credited() {
    let t = third_party();
    assert!(t.contains("## Quiet.md"), "a section of its own");
    assert!(t.contains("Copyright (c) 2026 s1dashu"));
    assert!(t.contains("Permission is hereby granted, free of charge"), "the MIT text in full");
    for f in FROM_QUIET {
        assert!(t.contains(&format!("`{f}`")), "{f} isn't listed");
        let text = std::fs::read_to_string(format!("{ROOT}/{f}")).unwrap();
        let head: String = text.lines().take(20).collect::<Vec<_>>().join("\n");
        assert!(head.contains(QUIET_LINE), "{f} lacks the header line near its top");
    }
}
