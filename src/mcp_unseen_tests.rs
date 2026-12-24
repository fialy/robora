//! A locked note reads the same as no note, through the AI's tools
//! (locked-slug-reads-as-missing.md): the AI writes `[[1a2]]` (a locked
//! note's old slug) and `[[9z9]]` (no note), and nothing it reads back,
//! searches or is told tells them apart.

use learning_skills_core::ai_access::{AiAccess, Trust};
use learning_skills_core::{DocId, Library};
use serde_json::{Value, json};

fn ctx() -> super::Ctx<'static> {
    static ASSETS: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    super::Ctx { assets: ASSETS.get_or_init(|| std::env::temp_dir().join("lsk-unseen-assets")), web_ok: false }
}

/// Two notes it may edit, and a locked one under the old slug `1a2`.
fn library() -> (Library, AiAccess, DocId, DocId) {
    let mut lib = Library::new();
    let one = lib.create_note("SYNC TEST one", None).unwrap();
    let two = lib.create_note("SYNC TEST two", None).unwrap();
    let locked = lib.add_with_slug("SYNC TEST hidden", None, "1a2").unwrap();
    lib.get_mut(locked).unwrap().blocks = learning_skills_core::format::markdown::from_markdown("Its own words.");
    (lib, AiAccess::new(Trust::EditsAllowed, [locked], []), one, two)
}

fn call(lib: &mut Library, a: &AiAccess, tool: &str, args: Value) -> Result<String, String> {
    super::apply(lib, &ctx(), a, tool, &args).map(|v| v.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"))
}

/// The placeholders' numbers out: the chat's map is shared by the tests.
fn same_shape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("link not shown ") {
        let (head, tail) = rest.split_at(i + "link not shown ".len());
        out.push_str(head);
        out.push('N');
        rest = tail.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
    }
    out.push_str(rest);
    out
}

#[test]
fn a_written_link_reads_back_alike() {
    let (mut lib, a, one, two) = library();
    for (id, slug) in [(one, "1a2"), (two, "9z9")] {
        call(&mut lib, &a, "append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": format!("Near [[{slug}]] words.") })).unwrap();
    }
    let read = |lib: &mut Library, id: DocId| {
        let r = call(lib, &a, "read_note", json!({ "id_or_slug": id.0.to_string() })).unwrap();
        let v: Value = serde_json::from_str(&r).unwrap();
        same_shape(v["markdown"].as_str().expect("its markdown"))
    };
    let (r1, r2) = (read(&mut lib, one), read(&mut lib, two));
    assert_eq!(r1, r2);
    assert!(r1.contains("[[link not shown N]]") && !r1.contains("1a2") && !r2.contains("9z9"), "{r1}");
}

#[test]
fn search_reads_both_alike() {
    let (mut lib, a, one, two) = library();
    for (id, slug) in [(one, "1a2"), (two, "9z9")] {
        call(&mut lib, &a, "append_to_note", json!({ "id_or_slug": id.0.to_string(), "markdown": format!("Nearby [[{slug}]] words.") })).unwrap();
    }
    let hits = |lib: &mut Library, q: &str| -> Vec<Value> { serde_json::from_str(&call(lib, &a, "search", json!({ "query": q })).unwrap()).unwrap() };
    let found = hits(&mut lib, "nearby");
    assert_eq!(found.len(), 2, "{found:?}");
    let snip = |i: usize| found[i]["snippet"].as_str().unwrap().to_string();
    assert_eq!(snip(0), snip(1));
    assert!(snip(0).contains("a link not shown"), "{}", snip(0));
    // Neither target's name is matched.
    assert!(hits(&mut lib, "1a2").is_empty() && hits(&mut lib, "9z9").is_empty());
    // A block's own text in the hit (its Markdown), alike too.
    let blocks = |lib: &mut Library, id: DocId| {
        let v = hits(lib, "nearby");
        let hit = v.iter().find(|h| h["id"] == id.0).cloned().unwrap();
        hit["blocks"].as_array().unwrap().iter().map(|b| same_shape(b["markdown"].as_str().unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(blocks(&mut lib, one), blocks(&mut lib, two));
}

/// What already read the same, pinned: the error words for a slug, the
/// notes listed, an unknown or old placeholder sent back.
#[test]
fn what_already_reads_alike_stays_so() {
    let (mut lib, a, one, _) = library();
    let err = |lib: &mut Library, tool: &str, args: Value| call(lib, &a, tool, args).unwrap_err();
    for (tool, key) in [("read_note", "id_or_slug"), ("list_notes", "parent"), ("view_image", "id_or_slug")] {
        let (e1, e2) = (err(&mut lib, tool, json!({ key: "1a2" })), err(&mut lib, tool, json!({ key: "9z9" })));
        assert_eq!(e1.replace("1a2", "X"), e2.replace("9z9", "X"), "{tool}");
    }
    let listed = call(&mut lib, &a, "list_notes", json!({})).unwrap();
    assert!(!listed.contains("hidden") && !listed.contains("1a2"), "{listed}");
    for old in ["[[locked note 1]]", "[[link not shown 99]]"] {
        let e = err(&mut lib, "append_to_note", json!({ "id_or_slug": one.0.to_string(), "markdown": format!("x {old}") }));
        assert!(e.contains("isn't a link this chat was shown"), "{e}");
    }
}

/// His own stored link to a locked note is left as it is by an AI edit
/// elsewhere in the note, and one the AI writes to a note it may see stays
/// a link.
#[test]
fn his_links_stay_and_a_seen_link_stays_a_link() {
    let (mut lib, a, one, two) = library();
    let url = learning_skills_core::links::NoteLink::note("1a2").url();
    let mut his = learning_skills_core::format::markdown::from_markdown("Mine: hidden");
    let n = his[0].text.text.len();
    his[0].text.update_marks(6..n, |m| m.link = Some(url.clone()));
    lib.get_mut(one).unwrap().blocks = his.clone();
    call(&mut lib, &a, "append_to_note", json!({ "id_or_slug": one.0.to_string(), "markdown": "More." })).unwrap();
    assert_eq!(lib.get(one).unwrap().blocks[0].text, his[0].text, "his link as it was");
    let slug = lib.slug(two).unwrap().to_string();
    call(&mut lib, &a, "append_to_note", json!({ "id_or_slug": one.0.to_string(), "markdown": format!("See [[{slug}]].") })).unwrap();
    let last = lib.get(one).unwrap().blocks.last().unwrap().text.clone();
    assert!(last.text.contains("SYNC TEST two") && last.spans().any(|(_, m)| m.link.is_some()), "{last:?}");
}
