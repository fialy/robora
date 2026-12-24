use super::*;
use learning_skills_core::ai_access::Trust;
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::format::markdown::from_markdown;

/// A library with an open note "Scales" that links to a locked note
/// whose title has a word found nowhere else.
fn setup() -> (Library, DocId, DocId, DocId) {
    let mut lib = Library::new();
    let open = lib.create_note("Scales", None).unwrap();
    let secret = lib.create_note("Zanzibarx diary", None).unwrap();
    let other = lib.create_note("Chords", None).unwrap();
    lib.get_mut(secret).unwrap().blocks = from_markdown("Zanzibarx body");
    lib.get_mut(open).unwrap().blocks = from_markdown("C major and [[Zanzibarx diary]] too\n\nsecond line\n\nthird");
    (lib, open, secret, other)
}

fn view<'a>(current: DocId, core: &'a Core, tabs: Vec<DocId>) -> View<'a> {
    View { current: Some(current), core, tabs, active_tab: 0, sidebar: Some("notes"), subtree: false, agent: true }
}

fn core_of(lib: &Library, id: DocId) -> Core {
    Core::new(lib.get(id).unwrap().clone())
}

#[test]
fn it_names_the_open_note_the_selection_the_tabs_panels_and_trust() {
    let (lib, open, secret, other) = setup();
    let access = AiAccess::new(Trust::AskEach, [secret], [open]);
    let mut core = core_of(&lib, open);
    let (b0, b1) = (core.doc.blocks[0].id, core.doc.blocks[1].id);
    core.sel = Some(Sel { anchor: Pos { block: b0, offset: 2 }, caret: Pos { block: b1, offset: 6 } });
    let c = context(&lib, &access, &view(open, &core, vec![open, other]));
    assert_eq!(c["note"]["id"], open.0);
    assert_eq!(c["note"]["title"], "Scales");
    assert_eq!(c["note"]["slug"].as_str(), lib.slug(open));
    assert_eq!(c["note"]["hands_off"], true);
    assert_eq!(c["selection"]["blocks"], json!([b0.0.to_string(), b1.0.to_string()]));
    assert_eq!(c["selection"]["cursor"]["block"], b1.0.to_string());
    assert_eq!(c["selection"]["cursor"]["offset"], 6);
    let text = c["selection"]["text"].as_str().unwrap();
    assert!(text.starts_with("major and ") && text.ends_with("\nsecond"), "{text}");
    assert_eq!(c["tabs"], json!([{ "id": open.0, "title": "Scales", "active": true }, { "id": other.0, "title": "Chords", "active": false }]));
    assert_eq!(c["panels"], json!({ "sidebar": "notes", "subtree": false, "agent": true }));
    assert_eq!(c["trust"], "ask_each_time");
}

#[test]
fn a_locked_note_never_shows_open_in_a_tab_or_linked_in_the_selection() {
    let (lib, open, secret, _) = setup();
    let access = AiAccess::new(Trust::EditsAllowed, [secret], []);
    // The link to it, selected in the open note.
    let mut core = core_of(&lib, open);
    let b0 = core.doc.blocks[0].id;
    let len = core.doc.blocks[0].text.text.len();
    core.sel = Some(Sel { anchor: Pos { block: b0, offset: 0 }, caret: Pos { block: b0, offset: len } });
    let c = context(&lib, &access, &view(open, &core, vec![open, secret]));
    let all = c.to_string();
    assert!(!all.contains("Zanzibarx"), "{all}");
    assert!(!all.contains(lib.slug(secret).unwrap()), "{all}");
    assert!(!all.contains(&format!("\"id\":{}", secret.0)), "{all}");
    assert!(c["selection"]["text"].as_str().unwrap().contains(learning_skills_core::ai_access::UNSEEN_WORDS));
    assert_eq!(c["tabs"][1], json!({ "title": LOCKED_TAB, "active": false }));
    // It's the open note: only that one is open, nothing of it.
    let mut core = core_of(&lib, secret);
    let b = core.doc.blocks[0].id;
    core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: 9 } });
    let c = context(&lib, &access, &view(secret, &core, vec![secret]));
    let all = c.to_string();
    assert!(!all.contains("Zanzibarx") && !all.contains(lib.slug(secret).unwrap()) && !all.contains(&b.0.to_string()), "{all}");
    assert_eq!(c["note"], LOCKED_OPEN);
    assert_eq!(c["selection"], Value::Null);
}

#[test]
fn a_long_selection_is_cut_and_says_so_and_a_caret_is_just_the_cursor() {
    let mut lib = Library::new();
    let id = lib.create_note("Long", None).unwrap();
    lib.get_mut(id).unwrap().blocks = from_markdown(&"é".repeat(MAX_SELECTION));
    let access = AiAccess::new(Trust::EditsAllowed, [], []);
    let mut core = core_of(&lib, id);
    let b = core.doc.blocks[0].id;
    core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: 2 * MAX_SELECTION } });
    let c = context(&lib, &access, &view(id, &core, vec![id]));
    let text = c["selection"]["text"].as_str().unwrap();
    assert!(text.len() < MAX_SELECTION + 100);
    assert!(text.ends_with(&format!("(cut here: {} more characters; read_note has the whole note)", MAX_SELECTION / 2)), "{}", &text[text.len() - 80..]);
    core.sel = Some(Sel::caret(Pos { block: b, offset: 4 }));
    let c = context(&lib, &access, &view(id, &core, vec![id]));
    assert_eq!(c["selection"], json!({ "cursor": { "block": b.0.to_string(), "offset": 4 }, "text": "", "blocks": [] }));
    // No note open at all.
    let empty = Core::empty();
    let c = context(&lib, &access, &View { current: None, core: &empty, tabs: vec![], active_tab: 0, sidebar: None, subtree: false, agent: false });
    assert_eq!((c["note"].clone(), c["selection"].clone()), (Value::Null, Value::Null));
}

/// The short form sent with each message: one line, the same facts, a
/// long selection cut at 2 KB, a locked note still hidden.
#[test]
fn the_short_form_is_one_line_with_a_shorter_selection() {
    let (mut lib, open, secret, other) = setup();
    let long = "x".repeat(SHORT_SELECTION + 500);
    lib.get_mut(other).unwrap().blocks = from_markdown(&long);
    let access = AiAccess::new(Trust::EditsAllowed, [secret], []);
    let mut core = core_of(&lib, other);
    let b = core.doc.blocks[0].id;
    core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: long.len() } });
    let s = on_screen(&lib, &access, &view(other, &core, vec![other, secret, open]));
    assert!(!s.contains('\n'), "one line");
    let c: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(c["note"]["title"], "Chords");
    assert_eq!(c["trust"], "edits_allowed");
    let text = c["selection"]["text"].as_str().unwrap();
    assert!(text.starts_with(&"x".repeat(SHORT_SELECTION)) && text.ends_with("(cut here: 500 more characters; get_context has more)"), "{}", &text[text.len() - 80..]);
    assert!(!s.contains("Zanzibarx"), "the locked tab stays hidden");
    // A short selection is as get_context gives it.
    core.sel = Some(Sel { anchor: Pos { block: b, offset: 0 }, caret: Pos { block: b, offset: 3 } });
    let v = view(other, &core, vec![other]);
    assert_eq!(serde_json::from_str::<Value>(&on_screen(&lib, &access, &v)).unwrap(), context(&lib, &access, &v));
}

/// A `[[slug|alias]]` typed out to a locked note, selected from inside
/// its brackets, or to its middle: none of its words or slug goes, only
/// "locked note"; the text around it as selected.
#[test]
fn a_typed_link_partly_selected_still_hides_the_locked_note() {
    let (mut lib, open, secret, _) = setup();
    let slug = lib.slug(secret).unwrap().to_string();
    let typed = format!("Before [[{slug}|Zanzibarx alias]] after");
    lib.get_mut(open).unwrap().blocks[0].text = learning_skills_core::RichText::plain(typed.clone());
    let access = AiAccess::new(Trust::EditsAllowed, [secret], []);
    let mut core = core_of(&lib, open);
    let b0 = core.doc.blocks[0].id;
    let inside = typed.find("Zanz").unwrap();
    for (from, to) in [(inside, typed.len()), (0, inside + 3), (9, inside + 6)] {
        core.sel = Some(Sel { anchor: Pos { block: b0, offset: from }, caret: Pos { block: b0, offset: to } });
        let c = context(&lib, &access, &view(open, &core, vec![open]));
        let text = c["selection"]["text"].as_str().unwrap();
        assert!(!text.contains("Zanz") && !text.contains(&slug[..8.min(slug.len())]) && !text.contains("alias"), "{from}..{to}: {text}");
        assert!(text.contains(learning_skills_core::ai_access::UNSEEN_WORDS), "{from}..{to}: {text}");
    }
}

/// A selected link to a locked note and one to no note read alike
/// (locked-slug-reads-as-missing.md).
#[test]
fn a_selected_locked_link_and_a_missing_one_read_alike() {
    let mut lib = Library::new();
    let open = lib.create_note("SYNC TEST open", None).unwrap();
    let locked = lib.add_with_slug("SYNC TEST hidden", None, "1a2").unwrap();
    lib.get_mut(open).unwrap().blocks = from_markdown("one [[1a2]] end\n\none [[9z9]] end");
    let access = AiAccess::new(Trust::EditsAllowed, [locked], []);
    let mut core = core_of(&lib, open);
    let said = |core: &mut Core, i: usize| {
        let b = &core.doc.blocks[i];
        core.sel = Some(Sel { anchor: Pos { block: b.id, offset: 0 }, caret: Pos { block: b.id, offset: b.text.text.len() } });
        context(&lib, &access, &view(open, core, vec![open]))["selection"]["text"].as_str().unwrap().to_string()
    };
    let (a, b) = (said(&mut core, 0), said(&mut core, 1));
    assert_eq!(a, b);
    assert_eq!(a, "one a link not shown end");
}
