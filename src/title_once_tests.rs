//! The title is the note's own field, never a block (the owner's "GPU
//! basics": each AI write added "# GPU basics" again). read_note and the
//! prompt's open note give the body alone; a write that starts with the
//! title as a heading doesn't put it in the body.

use crate::mcp::{Ctx, apply};
use learning_skills_core::ai_access::{AiAccess, Trust};
use learning_skills_core::format::markdown::from_markdown;
use learning_skills_core::{BlockKind, DocId, Library};
use serde_json::{Value, json};

fn run(lib: &mut Library, tool: &str, args: Value) -> Result<Vec<Value>, String> {
    let assets = std::env::temp_dir().join(format!("lsa-title-{}", std::process::id())).join("assets");
    apply(lib, &Ctx { assets: &assets, web_ok: false }, &Default::default(), tool, &args)
}

fn reply(r: Vec<Value>) -> Value {
    serde_json::from_str(r[0]["text"].as_str().unwrap()).unwrap()
}

fn note(body: &str) -> (Library, DocId) {
    let mut lib = Library::new();
    let id = lib.create_note("GPU basics", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(body);
    (lib, id)
}

fn headings(lib: &Library, id: DocId) -> Vec<String> {
    lib.get(id).unwrap().blocks.iter().filter(|b| matches!(b.kind, BlockKind::Heading { level: 1 })).map(|b| b.text.text.clone()).collect()
}

#[test]
fn reading_and_writing_back_the_same_text_changes_nothing_twice_over() {
    let (mut lib, id) = note("Shaders run on the GPU.\n\n## Memory\n\nVRAM is fast.");
    let before = lib.get(id).unwrap().blocks.clone();
    for _ in 0..2 {
        let md = reply(run(&mut lib, "read_note", json!({ "id_or_slug": id.0.to_string() })).unwrap())["markdown"].as_str().unwrap().to_string();
        assert!(!md.contains("# GPU basics"), "the body alone: {md}");
        run(&mut lib, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": md })).unwrap();
        assert_eq!(lib.get(id).unwrap().blocks, before, "the same blocks with the same ids");
    }
}

#[test]
fn a_write_that_starts_with_the_title_adds_no_heading() {
    let (mut lib, id) = note("old");
    for md in ["# GPU basics\n\nnew body", "#  GPU basics  \n\nnew body", "\n# GPU basics\nnew body"] {
        run(&mut lib, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": md })).unwrap();
        assert!(headings(&lib, id).is_empty(), "{md:?}: {:?}", headings(&lib, id));
        assert_eq!(lib.get(id).unwrap().blocks[0].text.text, "new body");
    }
}

#[test]
fn a_heading_with_other_words_is_kept() {
    let (mut lib, id) = note("old");
    run(&mut lib, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "# GPU basics, part two\n\nbody" })).unwrap();
    assert_eq!(headings(&lib, id), ["GPU basics, part two"]);
    // The title again further down is the writer's own: kept.
    run(&mut lib, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": "intro\n\n# GPU basics\n\nbody" })).unwrap();
    assert_eq!(headings(&lib, id), ["GPU basics"]);
}

#[test]
fn a_new_note_with_its_title_as_the_first_line_gets_it_once() {
    let mut lib = Library::new();
    let v = reply(run(&mut lib, "create_note", json!({ "title": "GPU basics", "markdown": "# GPU basics\n\nbody" })).unwrap());
    let id = DocId(v["id"].as_u64().unwrap());
    assert!(headings(&lib, id).is_empty(), "{:?}", headings(&lib, id));
    assert_eq!(lib.get(id).unwrap().title.text, "GPU basics");
}

#[test]
fn the_block_tools_add_no_title_heading_and_read_note_lists_no_title_block() {
    let (mut lib, id) = note("one\n\ntwo");
    let s = id.0.to_string();
    let blocks = reply(run(&mut lib, "read_note", json!({ "id_or_slug": s, "blocks": true })).unwrap());
    let listed: Vec<&str> = blocks["blocks"].as_array().unwrap().iter().map(|b| b["markdown"].as_str().unwrap()).collect();
    assert_eq!(listed, ["one", "two"], "no title block");
    let first = blocks["blocks"][0]["id"].as_u64().unwrap();
    run(&mut lib, "append_to_note", json!({ "id_or_slug": s, "markdown": "# GPU basics\n\nthree" })).unwrap();
    run(&mut lib, "replace_block", json!({ "id_or_slug": s, "block": first, "markdown": "# GPU basics\n\nONE" })).unwrap();
    run(&mut lib, "insert_after_block", json!({ "id_or_slug": s, "block": first, "markdown": "# GPU basics\n\nhalf" })).unwrap();
    assert!(headings(&lib, id).is_empty(), "{:?}", headings(&lib, id));
    let texts: Vec<_> = lib.get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect();
    assert_eq!(texts, ["ONE", "half", "two", "three"]);
}

/// The open note in a prompt (Claude, Ollama, Live, the iPhone's turns):
/// its body, the title given on its own line.
#[test]
fn the_prompts_open_note_is_its_body() {
    let (lib, id) = note("Shaders run on the GPU.");
    let access = AiAccess::new(Trust::default(), [], []);
    match crate::ai_lock::open_note(&lib, Some(id), &access) {
        crate::ai_lock::OpenNote::Shown { title, markdown, .. } => {
            assert_eq!(title, "GPU basics");
            assert!(!markdown.contains("# GPU basics"), "{markdown}");
            assert!(markdown.contains("Shaders run on the GPU."));
        }
        other => panic!("{other:?}"),
    }
}
