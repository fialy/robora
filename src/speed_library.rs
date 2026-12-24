//! A generated library of the owner's size, for timing the AI on
//! (docs/tasks/agent-speed.md): never his real one. Run by hand:
//!
//!   LSK_SPEED_LIB=/path/to/new/folder cargo test -p learning-skills-app \
//!       speed_library -- --ignored
//!
//! It writes `library.db` there: 1,600 notes titled "SYNC TEST speed …"
//! in 40 roots of 39 children, about 30 blocks each (47,000 in all).

use learning_skills_core::ai_access::{AiAccess, Trust};

pub const NOTES: usize = 1_600;
pub const BLOCKS_PER_NOTE: usize = 30;

/// One note's body: headings, paragraphs and a list, as a real note has.
fn body(n: usize) -> String {
    let mut md = String::new();
    for b in 0..BLOCKS_PER_NOTE {
        match b % 6 {
            0 => md.push_str(&format!("## Part {b} of note {n}\n\n")),
            1 | 2 => md.push_str(&format!(
                "Paragraph {b} of generated note {n}: spaced repetition, retrieval practice and interleaving, written out at about the length of a real paragraph so search has work to do.\n\n"
            )),
            3 => md.push_str(&format!("- point {b}a of note {n}\n")),
            4 => md.push_str(&format!("- point {b}b of note {n}\n\n")),
            _ => md.push_str(&format!("> A quote in note {n}, block {b}.\n\n")),
        }
    }
    md
}

/// `notes` generated notes into `lib`, 40 to a root, as `create_note`
/// makes them.
pub fn fill(lib: &mut learning_skills_core::Library, notes: usize, assets: &std::path::Path) {
    let access = AiAccess::new(Trust::default(), [], []);
    let ctx = crate::mcp::Ctx { assets, web_ok: false };
    let mut root = None;
    for n in 0..notes {
        let mut args = serde_json::json!({ "title": format!("SYNC TEST speed {n:04}"), "markdown": body(n) });
        if n % 40 != 0 {
            args["parent"] = serde_json::json!(root);
        }
        let made = crate::mcp::apply(lib, &ctx, &access, "create_note", &args).unwrap();
        if n % 40 == 0 {
            let v: serde_json::Value = serde_json::from_str(made[0]["text"].as_str().unwrap()).unwrap();
            root = v["slug"].as_str().map(String::from);
        }
    }
}

#[test]
#[ignore = "makes a 1,600-note library for timing; run by hand with LSK_SPEED_LIB"]
fn speed_library() {
    let Ok(out) = std::env::var("LSK_SPEED_LIB") else {
        panic!("set LSK_SPEED_LIB to an empty folder");
    };
    let out = std::path::PathBuf::from(out);
    assert!(!out.join("library.db").exists(), "{} has a library already", out.display());
    let real = crate::persistence::real_app_dir();
    assert!(!out.starts_with(&real), "never the real data folder");
    std::fs::create_dir_all(&out).unwrap();
    crate::persistence::use_test_dir(&out);
    let mut lib = crate::persistence::open_library().unwrap();
    fill(&mut lib, NOTES, &out.join("assets"));
    crate::persistence::save_changes(&mut lib);
    let back = crate::persistence::load_at(&out.join("library.db")).unwrap();
    let mut stack: Vec<_> = back.roots().to_vec();
    let mut blocks = 0;
    while let Some(id) = stack.pop() {
        blocks += back.get(id).map_or(0, |d| d.blocks.len());
        stack.extend_from_slice(back.children(id));
    }
    eprintln!("{}: {} notes, {blocks} blocks", out.display(), back.len());
}

/// The app's own fresh prompt for `LSK_SPEED_MSG`, sent from generated
/// note `LSK_SPEED_NOTE` (default 0001) of the library at `LSK_SPEED_LIB`,
/// written to `LSK_SPEED_PROMPT`. Its section sizes go to stderr.
#[test]
#[ignore = "writes the app's prompt for timing; run by hand"]
fn speed_prompt() {
    let dir = std::path::PathBuf::from(std::env::var("LSK_SPEED_LIB").expect("LSK_SPEED_LIB"));
    let out = std::env::var("LSK_SPEED_PROMPT").expect("LSK_SPEED_PROMPT");
    let msg = std::env::var("LSK_SPEED_MSG").expect("LSK_SPEED_MSG");
    let which = std::env::var("LSK_SPEED_NOTE").unwrap_or_else(|_| "0001".into());
    // A copy's folder only (the prompt reads settings through it).
    let tmp = std::env::temp_dir().join(format!("lsk-speed-prompt-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    crate::persistence::use_test_dir(&tmp);
    let lib = crate::persistence::load_at(&dir.join("library.db")).unwrap();
    let mut stack: Vec<_> = lib.roots().to_vec();
    let mut found = None;
    while let Some(id) = stack.pop() {
        if lib.get(id).is_some_and(|d| d.title.text == format!("SYNC TEST speed {which}")) {
            found = Some(id);
        }
        stack.extend_from_slice(lib.children(id));
    }
    let id = found.expect("that note");
    let slug = lib.slug(id).unwrap().to_string();
    let note = crate::app::prompt_note(&slug, &lib);
    let access = AiAccess::new(Trust::default(), [], []);
    let core = learning_skills_core::editor::Core::new(lib.get(id).unwrap().clone());
    let view = crate::ai_context::View { current: Some(id), core: &core, tabs: vec![id], active_tab: 0, sidebar: Some("notes"), subtree: false, agent: true };
    let screen = crate::ai_context::on_screen(&lib, &access, &view);
    let fresh = crate::app::compose_prompt(note.as_ref(), Some(&screen), &msg, crate::app::PromptMode::Fresh { history: None, web: false });
    std::fs::write(&out, &fresh).unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    eprintln!("slug {slug}; fresh prompt {} bytes, screen line {} bytes", fresh.len(), screen.len());
}

/// How long `persistence::load` takes on the library at `LSK_SPEED_LIB`
/// (the full reload after every reply), 5 times.
#[test]
#[ignore = "times the full library load; run by hand"]
fn speed_load() {
    let dir = std::path::PathBuf::from(std::env::var("LSK_SPEED_LIB").expect("LSK_SPEED_LIB"));
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let lib = crate::persistence::load_at(&dir.join("library.db")).unwrap();
        eprintln!("load: {:.1} ms ({} notes)", t.elapsed().as_secs_f64() * 1000., lib.len());
    }
}
