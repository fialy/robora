//! The trust level and hands-off notes in every tool call (`apply_checked`).
use super::*;
use learning_skills_core::ai_access::{AiAccess, Effect, Trust, with_descendants};
use learning_skills_core::{Block, BlockKind};

struct Lib {
    lib: Library,
    piano: DocId,
    scales: DocId,
    private: DocId,
    child: DocId,
    locked: DocId,
}

/// Piano › (Scales, Private › Child, Locked). Private is hands-off,
/// Locked is locked.
fn library() -> Lib {
    let mut lib = Library::new();
    let piano = lib.create_note("Piano", None).unwrap();
    let scales = lib.create_note("Scales", Some(piano)).unwrap();
    let private = lib.create_note("Private", Some(piano)).unwrap();
    let child = lib.create_note("Child", Some(private)).unwrap();
    let locked = lib.create_note("Locked", Some(piano)).unwrap();
    for id in [scales, private, child] {
        lib.get_mut(id).unwrap().blocks = markdown::from_markdown("one paragraph");
    }
    Lib { lib, piano, scales, private, child, locked }
}

fn access(l: &Lib, trust: Trust) -> AiAccess {
    AiAccess::new(trust, [l.locked], [l.private])
}

fn run(l: &mut Lib, trust: Trust, tool: &str, args: Value, asked: Asked) -> Result<Outcome, String> {
    let a = access(l, trust);
    let assets = std::env::temp_dir().join(format!("lsa-trust-{}", std::process::id())).join("assets");
    apply_checked(&mut l.lib, &Ctx { assets: &assets, web_ok: false }, &a, tool, &args, asked)
}

fn id(d: DocId) -> String {
    d.0.to_string()
}

const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";

#[test]
fn each_call_is_planned_with_its_effect_and_notes() {
    let l = library();
    let a = access(&l, Trust::EditsAllowed);
    let p = |tool: &str, args: Value| plan(&l.lib, &a, tool, &args).unwrap();
    assert_eq!(p("write_note", json!({ "id_or_slug": id(l.scales), "markdown": "x" })).effect, Effect::Edit);
    assert_eq!(p("write_note", json!({ "id_or_slug": id(l.scales), "markdown": "x" })).notes, vec![l.scales]);
    assert_eq!(p("add_svg", json!({ "note": l.scales.0, "svg": SVG })).notes, vec![l.scales]);
    assert_eq!(p("create_note", json!({ "title": "New", "parent": id(l.piano) })).notes, vec![l.piano]);
    assert!(p("create_note", json!({ "title": "New" })).notes.is_empty(), "the top level: the trust level only");
    let del = p("delete_note", json!({ "id_or_slug": id(l.private), "recursive": true }));
    assert_eq!((del.effect, del.notes), (Effect::Delete, with_descendants(&l.lib, l.private)));
    assert_eq!(del.question, "Delete \u{201C}Private\u{201D} and the note under it? This can't be undone.");
    for tool in ["read_note", "list_notes", "search", "view_image"] {
        assert_eq!(p(tool, json!({ "id_or_slug": id(l.scales), "query": "x" })).effect, Effect::Read, "{tool}");
    }
}

#[test]
fn a_delete_is_asked_about_and_done_only_on_yes() {
    for trust in [Trust::EditsAllowed, Trust::AskEach] {
        let mut l = library();
        let args = json!({ "id_or_slug": id(l.scales) });
        match run(&mut l, trust, "delete_note", args.clone(), Asked::No).unwrap() {
            Outcome::Ask(q) => assert_eq!(q, "Delete \u{201C}Scales\u{201D}? This can't be undone."),
            other => panic!("{trust:?}: {other:?}"),
        }
        assert!(l.lib.contains(l.scales), "asking deletes nothing");
        assert!(matches!(run(&mut l, trust, "delete_note", args, Asked::Yes).unwrap(), Outcome::Done(_)));
        assert!(!l.lib.contains(l.scales));
    }
    let mut l = library();
    let args = json!({ "id_or_slug": id(l.scales) });
    let e = run(&mut l, Trust::ReadOnly, "delete_note", args, Asked::Yes).unwrap_err();
    assert!(e.contains("only read"), "{e}");
    assert!(l.lib.contains(l.scales));
}

#[test]
fn edits_follow_the_trust_level() {
    let write = |l: &Lib| json!({ "id_or_slug": id(l.scales), "markdown": "changed" });
    let mut l = library();
    let w = write(&l);
    assert!(matches!(run(&mut l, Trust::EditsAllowed, "write_note", w, Asked::No).unwrap(), Outcome::Done(_)));
    let mut l2 = library();
    let w = write(&l2);
    assert!(matches!(run(&mut l2, Trust::AskEach, "write_note", w.clone(), Asked::No).unwrap(), Outcome::Ask(q) if q == "Let the assistant change \u{201C}Scales\u{201D}?"));
    assert!(!markdown::to_markdown(l2.lib.get(l2.scales).unwrap()).contains("changed"), "asking changes nothing");
    assert!(matches!(run(&mut l2, Trust::AskEach, "write_note", w, Asked::Yes).unwrap(), Outcome::Done(_)));
    let mut l3 = library();
    let w = write(&l3);
    assert!(run(&mut l3, Trust::ReadOnly, "write_note", w, Asked::No).unwrap_err().contains("only read"));
    // Reads go ahead at every level.
    for t in [Trust::ReadOnly, Trust::AskEach, Trust::EditsAllowed] {
        let s = id(l.scales);
        assert!(matches!(run(&mut l, t, "read_note", json!({ "id_or_slug": s }), Asked::No).unwrap(), Outcome::Done(_)), "{t:?}");
    }
}

#[test]
fn a_hands_off_note_is_read_but_never_changed() {
    let mut l = library();
    let p = id(l.private);
    let calls = [
        ("write_note", json!({ "id_or_slug": p, "markdown": "gone" })),
        ("add_svg", json!({ "note": p, "svg": SVG })),
        ("delete_note", json!({ "id_or_slug": p, "recursive": true })),
        ("create_note", json!({ "title": "Under it", "parent": p })),
        // A hands-off note deep inside a recursive delete.
        ("delete_note", json!({ "id_or_slug": id(l.piano), "recursive": true })),
    ];
    for (tool, args) in calls {
        for asked in [Asked::No, Asked::Yes] {
            let e = run(&mut l, Trust::EditsAllowed, tool, args.clone(), asked).expect_err(tool);
            assert!(e.contains("hands-off") || e.contains("can't change"), "{tool}: {e}");
        }
    }
    assert_eq!(l.lib.children(l.private), [l.child], "nothing made or deleted");
    assert!(l.lib.contains(l.piano));
    for tool in ["read_note", "view_image"] {
        let r = run(&mut l, Trust::EditsAllowed, tool, json!({ "id_or_slug": p }), Asked::No);
        assert!(!matches!(&r, Err(e) if e.contains("hands-off")), "{tool}: {r:?}");
    }
}

#[test]
fn a_recursive_delete_over_a_locked_note_doesnt_name_it() {
    let mut l = library();
    let a = AiAccess::new(Trust::EditsAllowed, [l.locked], []);
    let e = apply_checked(
        &mut l.lib,
        &Ctx { assets: std::path::Path::new("/nonexistent"), web_ok: false },
        &a,
        "delete_note",
        &json!({ "id_or_slug": id(l.piano), "recursive": true }),
        Asked::Yes,
    )
    .unwrap_err();
    assert!(e.contains("is hands-off") && !e.contains("Locked"), "{e}");
    assert!(l.lib.contains(l.locked));
}

#[test]
fn while_a_question_is_open_changes_wait_and_reads_go_ahead() {
    let mut l = library();
    let s = id(l.scales);
    for (tool, args) in [
        ("write_note", json!({ "id_or_slug": s, "markdown": "x" })),
        ("create_note", json!({ "title": "New" })),
        ("delete_note", json!({ "id_or_slug": s })),
    ] {
        assert_eq!(run(&mut l, Trust::EditsAllowed, tool, args, Asked::Busy).unwrap_err(), WAITING, "{tool}");
    }
    assert!(matches!(run(&mut l, Trust::EditsAllowed, "read_note", json!({ "id_or_slug": s }), Asked::Busy).unwrap(), Outcome::Done(_)));
}

#[test]
fn the_recursive_rule_comes_before_any_question() {
    let mut l = library();
    let args = json!({ "id_or_slug": id(l.piano) });
    let e = run(&mut l, Trust::EditsAllowed, "delete_note", args, Asked::No).unwrap_err();
    assert!(e.contains("recursive"), "{e}");
}

#[test]
fn with_the_app_closed_a_call_that_needs_asking_is_refused() {
    let dir = std::env::temp_dir().join(format!("lsa-trust-direct-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let conn = persistence::open_at(&dir.join("library.db")).unwrap();
    let mut l = library();
    persistence::save_changes_in(&conn, &mut l.lib, 100).unwrap();
    crate::ai_lock::set_in(&conn, crate::ai_lock::List::HandsOff, &[l.private], true).unwrap();
    let assets = dir.join("assets");
    let cx = Ctx { assets: &assets, web_ok: false };
    let e = direct_in(&conn, &cx, "delete_note", &json!({ "id_or_slug": id(l.scales) }), 200).unwrap_err();
    assert_eq!(e, OPEN_THE_APP);
    assert!(persistence::read_library(&conn).unwrap().contains(l.scales), "nothing deleted");
    // The hands-off list and the level come from meta too.
    let e = direct_in(&conn, &cx, "write_note", &json!({ "id_or_slug": id(l.private), "markdown": "x" }), 200).unwrap_err();
    assert!(e.contains("hands-off"), "{e}");
    conn.execute("INSERT INTO meta(key, value) VALUES (?, 'read_only') ON CONFLICT(key) DO UPDATE SET value = excluded.value", [crate::ai_lock::TRUST_KEY]).unwrap();
    let e = direct_in(&conn, &cx, "write_note", &json!({ "id_or_slug": id(l.scales), "markdown": "x" }), 200).unwrap_err();
    assert!(e.contains("only read"), "{e}");
    conn.execute("UPDATE meta SET value = 'full' WHERE key = ?", [crate::ai_lock::TRUST_KEY]).unwrap();
    assert_eq!(direct_in(&conn, &cx, "list_notes", &json!({}), 200).unwrap_err(), crate::ai_lock::UNREADABLE, "an unknown level is no level");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_checks_run_again_at_yes() {
    // Asked about at "ask each time", then the note made hands-off (or
    // locked) before the yes: the yes changes nothing.
    let mut l = library();
    let args = json!({ "id_or_slug": id(l.scales), "markdown": "changed" });
    assert!(matches!(run(&mut l, Trust::AskEach, "write_note", args.clone(), Asked::No).unwrap(), Outcome::Ask(_)));
    let assets = std::path::Path::new("/nonexistent");
    for meanwhile in [AiAccess::new(Trust::AskEach, [], [l.scales]), AiAccess::new(Trust::AskEach, [l.scales], [])] {
        let r = apply_checked(&mut l.lib, &Ctx { assets, web_ok: false }, &meanwhile, "write_note", &args, Asked::Yes);
        assert!(r.is_err(), "{r:?}");
    }
    assert!(!markdown::to_markdown(l.lib.get(l.scales).unwrap()).contains("changed"));
}

// ---- The app's commands (`run_command`, `list_commands`) ----

fn allowed_cmd(l: &Lib, trust: Trust, id: &str, args: Value, asked: Asked) -> Result<Option<String>, String> {
    let a = access(l, trust);
    let p = plan(&l.lib, &a, "run_command", &json!({ "id": id, "args": args }))?;
    allowed(&l.lib, &a, &p, asked)
}

/// A new note follows "What the assistant may change": refused at
/// Nothing, asked at Ask each time, done at Edits; moving around goes
/// at every level.
#[test]
fn a_command_is_checked_by_its_effect_like_any_change() {
    let l = library();
    assert!(allowed_cmd(&l, Trust::ReadOnly, "note.new", json!({}), Asked::No).unwrap_err().contains("may only read"));
    assert_eq!(allowed_cmd(&l, Trust::AskEach, "note.new", json!({}), Asked::No).unwrap().as_deref(), Some("Let the assistant run \u{201C}New note\u{201D}?"));
    assert_eq!(allowed_cmd(&l, Trust::AskEach, "note.new", json!({}), Asked::Yes), Ok(None));
    assert_eq!(allowed_cmd(&l, Trust::EditsAllowed, "note.new", json!({}), Asked::No), Ok(None));
    assert_eq!(allowed_cmd(&l, Trust::EditsAllowed, "note.new", json!({}), Asked::Busy), Err(WAITING.into()), "a change waits for the open question");
    for trust in [Trust::ReadOnly, Trust::AskEach, Trust::EditsAllowed] {
        assert_eq!(allowed_cmd(&l, trust, "tab.next", json!({}), Asked::Busy), Ok(None), "{trust:?}");
        assert_eq!(allowed_cmd(&l, trust, "tab.go", json!({ "n": 2 }), Asked::No), Ok(None));
    }
}

#[test]
fn a_command_the_ai_may_not_run_or_bad_arguments_are_refused_before_anything() {
    let l = library();
    let e = |id: &str, args: Value| allowed_cmd(&l, Trust::EditsAllowed, id, args, Asked::No).unwrap_err();
    assert!(e("window.close", json!({})).contains("for the user only"));
    assert!(e("app.settings", json!({})).contains("for the user only"));
    assert!(e("ai.undo", json!({})).contains("for the user only"));
    assert!(e("no.such", json!({})).contains("no command"));
    assert!(e("tab.go", json!({ "n": 12 })).contains("from 1 to 9"));
    assert!(e("tab.go", json!({})).contains("missing"));
    assert!(e("tab.next", json!({ "x": 1 })).contains("no argument"));
    let a = access(&l, Trust::EditsAllowed);
    assert_eq!(plan(&l.lib, &a, "run_command", &json!({})).unwrap_err(), "id required");
}

#[test]
fn list_commands_shows_only_what_the_ai_may_run() {
    let mut l = library();
    let Ok(Outcome::Done(parts)) = run(&mut l, Trust::ReadOnly, "list_commands", json!({}), Asked::Busy) else { panic!() };
    let list: Vec<Value> = serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap();
    let ids: Vec<&str> = list.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"note.new") && ids.contains(&"tab.next") && ids.contains(&"search.open"));
    for never in ["window.close", "window.new", "app.settings", "ai.provider", "live.toggle", "editor.vim", "ai.undo", "study.session"] {
        assert!(!ids.contains(&never), "{never}");
    }
    let go = list.iter().find(|c| c["id"] == "tab.go").unwrap();
    assert_eq!(go["args"], json!({ "n": "a whole number from 1 to 9" }));
    assert_eq!(go["effect"], "navigate");
    assert_eq!(list.iter().find(|c| c["id"] == "note.new").unwrap()["effect"], "edit");
}

/// Without a window (the app not running), the window's tools say so.
#[test]
fn get_context_and_run_command_need_the_app() {
    let mut l = library();
    assert_eq!(run(&mut l, Trust::EditsAllowed, "get_context", json!({}), Asked::No).unwrap_err(), NOT_OPEN);
    assert_eq!(run(&mut l, Trust::EditsAllowed, "run_command", json!({ "id": "tab.next" }), Asked::No).unwrap_err(), NOT_OPEN);
    let before = l.lib.roots().len();
    assert_eq!(run(&mut l, Trust::EditsAllowed, "run_command", json!({ "id": "note.new" }), Asked::No).unwrap_err(), NOT_OPEN);
    assert_eq!(l.lib.roots().len(), before);
    // The tools are listed, and the bridge takes their names.
    let names: Vec<String> = tool_specs().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    for t in ["get_context", "list_commands", "run_command"] {
        assert!(names.iter().any(|n| n == t) && TOOLS.contains(&t), "{t}");
    }
}

// ---- Edits where you are (`ai_blocks`, the commands' arguments) ----

#[test]
fn an_edit_s_markdown_keeps_one_line_s_spaces_and_its_locked_links() {
    let l = library();
    let a = access(&l, Trust::EditsAllowed);
    let b = ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), None, " big ").unwrap();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].text.text, " big ", "the spaces around one line stay");
    assert_eq!(ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), None, "**big** ").unwrap()[0].text.text, "big ");
    // Two paragraphs: as Markdown reads them.
    assert_eq!(ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), None, "one\n\ntwo").unwrap().len(), 2);
    // A link to the locked note, as the AI was shown it, comes back real.
    let slug = l.lib.slug(l.locked).unwrap().to_string();
    let shown = redacted(&l.lib, &a, &format!("see [[{slug}]]"));
    assert!(shown.contains("[[link not shown ") && !shown.contains(&slug), "{shown}");
    let back = ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), None, &shown).unwrap();
    let doc = learning_skills_core::Document { blocks: back, ..Default::default() };
    assert!(markdown::to_markdown(&doc).contains(&slug) || markdown::to_markdown(&doc).contains("Locked"), "{}", markdown::to_markdown(&doc));
    assert!(ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), None, "see [[link not shown 999]]").unwrap_err().contains("nothing was changed"));
}

#[test]
fn an_edit_s_arguments_are_checked_before_anything() {
    let l = library();
    let e = |id: &str, args: Value| allowed_cmd(&l, Trust::EditsAllowed, id, args, Asked::No).unwrap_err();
    assert!(e("edit.insert_at_cursor", json!({})).contains("missing"));
    assert!(e("edit.insert_at_cursor", json!({ "markdown": 3 })).contains("string of Markdown"));
    assert!(e("edit.insert_at_cursor", json!({ "markdown": "x".repeat(crate::app::commands::MAX_EDIT + 1) })).contains("longer than"));
    assert!(e("edit.add_after", json!({ "markdown": "x", "block": 12 })).contains("block id"));
    assert!(e("edit.add_after", json!({ "markdown": "x", "block": "abc" })).contains("block id"));
    assert!(e("edit.add_after", json!({ "markdown": "x" })).contains("missing"));
    assert_eq!(allowed_cmd(&l, Trust::EditsAllowed, "edit.add_after", json!({ "markdown": "x", "block": "12" }), Asked::No), Ok(None));
    assert!(allowed_cmd(&l, Trust::ReadOnly, "edit.replace_selection", json!({ "markdown": "x" }), Asked::No).unwrap_err().contains("may only read"));
}

// ---- Going to and showing notes ----

#[test]
fn a_note_a_command_names_must_be_there_and_not_locked() {
    let l = library();
    let a = access(&l, Trust::ReadOnly);
    let p = |id: &str, args: Value| plan(&l.lib, &a, "run_command", &json!({ "id": id, "args": args }));
    let ok = p("note.open", json!({ "note": id(l.scales) })).unwrap();
    assert_eq!((ok.effect, ok.notes.clone()), (Effect::Navigate, vec![l.scales]));
    assert_eq!(allowed(&l.lib, &a, &ok, Asked::Busy), Ok(None), "moving around goes at every level, even while it asks");
    let slug = l.lib.slug(l.scales).unwrap().to_string();
    assert_eq!(p("sidebar.reveal", json!({ "note": slug })).unwrap().notes, vec![l.scales], "by slug too");
    // Locked: exactly as a note that isn't there.
    let locked = p("note.open", json!({ "note": id(l.locked) })).unwrap_err();
    let missing = p("note.open", json!({ "note": "999999" })).unwrap_err();
    assert_eq!(locked.replace(&id(l.locked), "X"), missing.replace("999999", "X"));
    let locked_slug = l.lib.slug(l.locked).unwrap().to_string();
    assert!(p("show.highlight", json!({ "note": locked_slug, "blocks": ["1"] })).unwrap_err().starts_with("no such note"));
    // Hands-off notes can be shown: showing changes nothing.
    assert_eq!(allowed(&l.lib, &a, &p("show.scroll_to", json!({ "note": id(l.private), "block": "1" })).unwrap(), Asked::No), Ok(None));
}

#[test]
fn the_show_commands_arguments_are_checked() {
    let l = library();
    let e = |id: &str, args: Value| allowed_cmd(&l, Trust::EditsAllowed, id, args, Asked::No).unwrap_err();
    let n = id(l.scales);
    assert!(e("note.open", json!({ "note": n, "where": "window" })).contains("one of: here, new_tab"));
    assert!(e("note.open", json!({})).contains("missing"));
    assert!(e("note.open", json!({ "note": 5 })).contains("id (as a string) or slug"));
    assert!(e("show.highlight", json!({ "note": n, "blocks": [] })).contains("list of 1 to 50"));
    assert!(e("show.highlight", json!({ "note": n, "blocks": ["1", 2] })).contains("list of 1 to 50"));
    let many: Vec<String> = (1..=51).map(|i| i.to_string()).collect();
    assert!(e("show.highlight", json!({ "note": n, "blocks": many })).contains("list of 1 to 50"));
    assert!(e("show.scroll_to", json!({ "note": n, "block": "x" })).contains("block id"));
    assert!(e("search.open", json!({ "query": "q".repeat(201) })).contains("at most 200"));
    for (id_, args) in [("search.open", json!({})), ("search.open", json!({ "query": "scales" })), ("note.open", json!({ "note": n })), ("note.open", json!({ "note": n, "where": "new_tab" }))] {
        assert_eq!(allowed_cmd(&l, Trust::ReadOnly, id_, args.clone(), Asked::No), Ok(None), "{id_} {args}");
    }
}

// ---- `search` finds a note made in the same session, by its title ----

fn titles_found(lib: &mut Library, q: &str) -> Vec<String> {
    let a = AiAccess::new(Trust::EditsAllowed, [], []);
    let assets = std::env::temp_dir().join("lsa-search-assets");
    let Ok(Outcome::Done(parts)) = apply_checked(lib, &Ctx { assets: &assets, web_ok: false }, &a, "search", &json!({ "query": q }), Asked::No) else { panic!() };
    let hits: Vec<Value> = serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap();
    hits.iter().map(|h| h["title"].as_str().unwrap().to_string()).collect()
}

#[test]
fn search_finds_a_note_just_made_by_its_title_however_the_words_are_given() {
    let mut l = library();
    let a = access(&l, Trust::EditsAllowed);
    let assets = std::env::temp_dir().join("lsa-search-assets");
    apply_checked(&mut l.lib, &Ctx { assets: &assets, web_ok: false }, &a, "create_note", &json!({ "title": "SYNC TEST 3b" }), Asked::No).unwrap();
    for q in ["SYNC TEST 3b", "sync test 3b", "3b", "test 3b sync", "sync  test 3b", "\"SYNC TEST 3b\""] {
        assert_eq!(titles_found(&mut l.lib, q), vec!["SYNC TEST 3b".to_string()], "query {q:?}");
    }
    // Every word must be there (in the title or the body), as in the app's own search.
    assert!(titles_found(&mut l.lib, "sync test 4c").is_empty());
    assert!(titles_found(&mut l.lib, "SYNC TEST 3b note").is_empty(), "\"note\" is in neither");
}

// ---- Renaming and moving notes ----

#[test]
fn rename_and_move_follow_the_locks_and_hands_off() {
    let l = library();
    let e = |trust: Trust, id: &str, args: Value| allowed_cmd(&l, trust, id, args, Asked::No);
    let edits = Trust::EditsAllowed;
    assert!(e(edits, "note.rename", json!({ "note": id(l.locked), "title": "x" })).unwrap_err().starts_with("no such note"));
    assert!(e(edits, "note.move", json!({ "note": id(l.locked) })).unwrap_err().starts_with("no such note"));
    assert!(e(edits, "note.move", json!({ "note": id(l.scales), "parent": id(l.locked) })).unwrap_err().starts_with("no such note"), "not under a locked note");
    assert!(e(edits, "note.rename", json!({ "note": id(l.private), "title": "x" })).unwrap_err().contains("hands-off"));
    assert!(e(edits, "note.move", json!({ "note": id(l.private) })).unwrap_err().contains("hands-off"));
    assert!(e(edits, "note.move", json!({ "note": id(l.scales), "parent": id(l.private) })).unwrap_err().contains("hands-off"), "not under a hands-off note");
    assert!(e(Trust::ReadOnly, "note.rename", json!({ "note": id(l.scales), "title": "x" })).unwrap_err().contains("may only read"));
    assert_eq!(e(edits, "note.move", json!({ "note": id(l.child), "parent": id(l.piano), "index": 0 })), Ok(None));
    assert_eq!(e(Trust::AskEach, "note.rename", json!({ "note": id(l.scales), "title": "Modes" })).unwrap().as_deref(), Some("Let the assistant rename \u{201C}Scales\u{201D} to \u{201C}Modes\u{201D}?"));
    assert_eq!(e(Trust::AskEach, "note.move", json!({ "note": id(l.scales), "parent": id(l.child) })).unwrap().as_deref(), Some("Let the assistant move \u{201C}Scales\u{201D} under \u{201C}Child\u{201D}?"));
    assert_eq!(e(Trust::AskEach, "note.move", json!({ "note": id(l.scales) })).unwrap().as_deref(), Some("Let the assistant move \u{201C}Scales\u{201D} to the top level?"));
    assert!(e(edits, "note.rename", json!({ "note": id(l.scales), "title": "t".repeat(201) })).unwrap_err().contains("at most 200"));
    assert!(e(edits, "note.move", json!({ "note": id(l.scales), "index": -1 })).unwrap_err().contains("whole number"));
}

/// The AI's index counts the siblings it sees: a locked one in between
/// is skipped over, never counted.
#[test]
fn a_move_s_index_counts_only_the_notes_the_ai_can_see() {
    let mut l = library();
    l.lib.create_note("After", Some(l.piano)).unwrap();
    let moving = l.lib.create_note("Moving", None).unwrap();
    // Piano's children: Scales, Private, Locked, After. The AI sees Scales, Private, After.
    let a = access(&l, Trust::EditsAllowed);
    let at = |n: Option<usize>| real_index(&l.lib, &a, Some(l.piano), moving, n);
    assert_eq!(at(Some(0)), 0, "before Scales");
    assert_eq!(at(Some(1)), 1, "before Private");
    assert_eq!(at(Some(2)), 3, "before After, past the locked note");
    assert_eq!(at(Some(3)), 4, "last");
    assert_eq!(at(None), 4, "last");
    assert_eq!(at(Some(99)), 4);
    // Under the same parent, the note itself isn't counted.
    assert_eq!(real_index(&l.lib, &a, Some(l.piano), l.scales, Some(1)), 2, "before After, among Private, Locked, After");
}

// ---- Pictures the AI writes (docs/design/ai-web-tools.md, part 4) ----

fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::new(3, 2).write_to(&mut out, ::image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Every picture's `src` in `d`, and every link's target.
fn shown(lib: &Library, d: DocId) -> (Vec<String>, Vec<String>) {
    let blocks = &lib.get(d).unwrap().blocks;
    let links = blocks.iter().flat_map(|b| b.text.spans()).filter_map(|(_, m)| m.link.clone()).collect();
    (pictures(blocks).into_iter().map(|(s, _)| s).collect(), links)
}

/// The AI could write `![](/Users/…/x.png)` and then look at that file.
/// A picture new to the note is kept only if it's a file in the library's
/// `assets/`; any other address or path becomes a link, by every tool.
#[test]
fn a_picture_the_ai_writes_is_kept_only_if_its_in_the_library() {
    let _dir = crate::persistence::TestDir::new("ai-pictures");
    let ours = crate::editor::image::store_image(&png(), "png", Some("cat")).unwrap();
    let assets = crate::persistence::assets_dir();
    let outside = assets.parent().unwrap().join("secret.png");
    std::fs::write(&outside, png()).unwrap();
    std::os::unix::fs::symlink(&outside, assets.join("linked.png")).unwrap();
    let bad = [
        outside.to_string_lossy().into_owned(),
        "../secret.png".to_string(),
        "linked.png".to_string(),
        "gone.png".to_string(),
        "https://evil.example/x.png?q=note-text".to_string(),
        "ééééééé.png".to_string(),
    ];
    for src in bad.iter().chain([&ours]) {
        let md = format!("Text.\n\n![A drawing]({src})");
        for tool in ["write_note", "append_to_note", "insert_after_block", "replace_block", "create_note"] {
            let mut l = library();
            let block = l.lib.get(l.scales).unwrap().blocks[0].id.0;
            let args = json!({ "id_or_slug": id(l.scales), "markdown": md, "block": block, "title": "New" });
            run(&mut l, Trust::EditsAllowed, tool, args, Asked::No).unwrap();
            let note = if tool == "create_note" { *l.lib.roots().iter().find(|&&r| r != l.piano).unwrap() } else { l.scales };
            let (pics, links) = shown(&l.lib, note);
            if *src == ours {
                assert_eq!((pics, links), (vec![ours.clone()], vec![]), "{tool}: a picture of the library stays one");
            } else {
                assert_eq!((pics, links), (vec![], vec![src.clone()]), "{tool}: {src}");
            }
        }
        // Where your cursor is (`edit.*`).
        let l = library();
        let b = ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), Some(l.scales), &md).unwrap();
        assert_eq!(pictures(&b).len(), usize::from(*src == ours), "edit.*: {src}");
    }
}

fn recordings(blocks: &[Block]) -> Vec<(String, u64)> {
    blocks.iter().filter_map(|b| if let BlockKind::Audio { src, .. } = &b.kind { Some((src.clone(), b.id.0)) } else { None }).collect()
}

/// The AI writes a note with a recording again, or a block beside it: the
/// recording is still there, the same block.
#[test]
fn a_recording_in_the_note_survives_the_ai() {
    let _dir = crate::persistence::TestDir::new("ai-recording");
    let src = "/Users/me/audio/6f1c.m4a";
    let mut l = library();
    let note = l.scales;
    let mut clip = Block::new(learning_skills_core::BlockId(777), BlockKind::Audio { src: src.into(), duration_s: 83.45978 });
    clip.text = learning_skills_core::RichText::plain("Lecture 3 (part 1) --> end");
    l.lib.get_mut(note).unwrap().blocks.push(clip.clone());
    let doc = l.lib.get(note).unwrap().clone();
    let md = markdown::to_markdown(&learning_skills_core::Document { blocks: doc.blocks.clone(), ..Default::default() });
    run(&mut l, Trust::EditsAllowed, "write_note", json!({ "id_or_slug": id(note), "markdown": format!("New first line.\n\n{md}") }), Asked::No).unwrap();
    let after = l.lib.get(note).unwrap().blocks.clone();
    assert_eq!(after.iter().find(|b| b.id.0 == 777), Some(&clip), "the same block");
    // Its own block replaced by itself.
    let own = markdown::to_markdown(&learning_skills_core::Document { blocks: vec![clip.clone()], ..Default::default() });
    run(&mut l, Trust::EditsAllowed, "replace_block", json!({ "id_or_slug": id(note), "block": 777, "markdown": own }), Asked::No).unwrap();
    assert_eq!(l.lib.get(note).unwrap().blocks.iter().find(|b| b.id.0 == 777), Some(&clip), "with its name");
}

/// Words an older version hid in a recording, more than a name: the AI
/// sees them below it,
/// and writing the note back keeps them, once.
#[test]
fn words_hidden_in_a_recording_survive_the_ai() {
    let _dir = crate::persistence::TestDir::new("ai-recording-words");
    let src = "/Users/me/audio/6f1c.m4a";
    let mut l = library();
    let note = l.scales;
    let mut clip = Block::new(learning_skills_core::BlockId(777), BlockKind::Audio { src: src.into(), duration_s: 3. });
    clip.text = learning_skills_core::RichText::plain("my hidden notes\nand more");
    clip.anchor = Some("rec".into());
    l.lib.get_mut(note).unwrap().blocks.push(clip);
    for _ in 0..2 {
        let doc = l.lib.get(note).unwrap().clone();
        let md = markdown::to_markdown(&learning_skills_core::Document { blocks: doc.blocks, ..Default::default() });
        assert_eq!(md.matches("my hidden notes").count(), 1, "{md}");
        run(&mut l, Trust::EditsAllowed, "write_note", json!({ "id_or_slug": id(note), "markdown": md }), Asked::No).unwrap();
        let after = &l.lib.get(note).unwrap().blocks;
        assert_eq!(recordings(after), [(src.to_string(), 777)]);
        let at = after.iter().position(|b| b.id.0 == 777).unwrap();
        assert_eq!(after[at].anchor.as_deref(), Some("rec"));
        assert_eq!((after[at + 1].kind.clone(), after[at + 1].text.text.as_str()), (BlockKind::Text, "my hidden notes\nand more"));
        assert_eq!(after.iter().filter(|b| b.text.text.contains("my hidden notes")).count(), 1);
    }
}

/// A recording the AI writes that isn't in that note stays text: it could
/// name any file on this Mac. Also the second time round.
#[test]
fn a_recording_the_ai_makes_up_stays_text() {
    let _dir = crate::persistence::TestDir::new("ai-recording-made-up");
    let line = "<!-- audio: /Users/me/private.m4a (3.0s): Lecture -->";
    for tool in ["write_note", "append_to_note", "insert_after_block", "replace_block", "create_note"] {
        let mut l = library();
        let block = l.lib.get(l.scales).unwrap().blocks[0].id.0;
        let args = json!({ "id_or_slug": id(l.scales), "markdown": format!("Text.\n\n{line}\n\n- item\n\n  {line}"), "block": block, "title": "New" });
        run(&mut l, Trust::EditsAllowed, tool, args, Asked::No).unwrap();
        let note = if tool == "create_note" { *l.lib.roots().iter().find(|&&r| r != l.piano).unwrap() } else { l.scales };
        let doc = l.lib.get(note).unwrap().clone();
        assert_eq!(recordings(&doc.blocks), [], "{tool}");
        assert_eq!(doc.blocks.iter().filter(|b| b.text.text == line).count(), 2, "{tool}: its words stay");
        // Read and written as any other edit does it, unchecked.
        let again = markdown::from_markdown(&markdown::to_markdown(&doc));
        assert_eq!(recordings(&again), [], "{tool}: and stays text");
    }
    let l = library();
    let b = ai_blocks(&l.lib, &access(&l, Trust::EditsAllowed), Some(l.scales), line).unwrap();
    assert_eq!(recordings(&b), [], "edit.*");
    // Nor a play button in its reply.
    assert_eq!(recordings(&crate::app::reply_blocks(line)), []);
}

/// A picture you put in the note yourself stays one when the AI writes
/// the note again, wherever it is; in another note it's new.
#[test]
fn a_picture_already_in_the_note_survives_the_ai() {
    let _dir = crate::persistence::TestDir::new("ai-pictures-kept");
    for src in ["https://example.com/mine.png", "/Users/me/Pictures/mine.png", "not-synced-yet.png"] {
        let md = format!("Mine.\n\n![]({src})");
        let mut l = library();
        l.lib.get_mut(l.scales).unwrap().blocks = markdown::from_markdown(&md);
        for note in [l.scales, l.piano] {
            let args = json!({ "id_or_slug": id(note), "markdown": format!("Longer. {md}") });
            run(&mut l, Trust::EditsAllowed, "write_note", args, Asked::No).unwrap();
        }
        assert_eq!(shown(&l.lib, l.scales).0, [src], "kept in its own note");
        assert_eq!(shown(&l.lib, l.piano), (vec![], vec![src.to_string()]), "a link in another");
    }
}

/// `view_image` shows only files in `assets/`, also for a path that's in
/// the note already.
#[test]
fn view_image_opens_nothing_outside_the_library() {
    let _dir = crate::persistence::TestDir::new("ai-view-outside");
    let ours = crate::editor::image::store_image(&png(), "png", Some("cat")).unwrap();
    let assets = crate::persistence::assets_dir();
    let outside = assets.parent().unwrap().join("secret.png");
    std::fs::write(&outside, png()).unwrap();
    std::os::unix::fs::symlink(&outside, assets.join("linked.png")).unwrap();
    for (src, there) in [(ours.as_str(), true), (outside.to_str().unwrap(), false), ("../secret.png", false), ("linked.png", false)] {
        let mut l = library();
        l.lib.get_mut(l.scales).unwrap().blocks =
            vec![learning_skills_core::Block::new(learning_skills_core::BlockId(1), learning_skills_core::BlockKind::Image { src: src.into(), alt: None, width: None })];
        let args = json!({ "id_or_slug": id(l.scales) });
        let Outcome::Done(parts) = run(&mut l, Trust::EditsAllowed, "view_image", args, Asked::No).unwrap() else { panic!() };
        assert_eq!(parts.iter().any(|p| p["type"] == "image"), there, "{src}: {parts:?}");
    }
}

/// A locked note's picture is a file in `assets/` too: knowing its name
/// from before the lock doesn't let the AI put it in another note, however
/// it's spelled (the Mac's disk ignores capitals; `x.png/` is `x.png`).
#[test]
fn a_locked_notes_picture_doesnt_come_back_in_another_note() {
    let _dir = crate::persistence::TestDir::new("ai-pictures-locked");
    let src = crate::editor::image::store_image(&png(), "png", Some("secret")).unwrap();
    let mut wrong = Vec::new();
    for spelled in [src.clone(), src.to_uppercase(), format!("{src}/"), format!("./{src}")] {
        let mut l = library();
        l.lib.get_mut(l.locked).unwrap().blocks = markdown::from_markdown(&format!("![]({src})"));
        let args = json!({ "id_or_slug": id(l.scales), "markdown": format!("![]({spelled})") });
        run(&mut l, Trust::EditsAllowed, "write_note", args, Asked::No).unwrap();
        if !shown(&l.lib, l.scales).0.is_empty() {
            wrong.push(spelled);
        }
    }
    assert!(wrong.is_empty(), "kept as a picture: {wrong:?}");
}

/// A delete over a locked note says nothing that shows it's there: the
/// count of notes under it is of those the AI can see, and the refusal
/// reads as a hands-off note's would. A note whose only note under it is
/// locked isn't deleted either, and says the same.
#[test]
fn a_delete_over_a_locked_note_doesnt_count_or_show_it() {
    let mut l = library();
    let solo = l.lib.create_note("Solo", None).unwrap();
    let hidden = l.lib.create_note("Hidden", Some(solo)).unwrap();
    let a = AiAccess::new(Trust::EditsAllowed, [l.locked, hidden], []);
    let ctx = Ctx { assets: std::path::Path::new("/nonexistent"), web_ok: false };
    let call = |lib: &mut Library, a: &AiAccess, id: DocId, rec: bool| apply_checked(lib, &ctx, a, "delete_note", &json!({ "id_or_slug": id.0.to_string(), "recursive": rec }), Asked::Yes).unwrap_err();
    // Piano has Scales, Private › Child and the locked note: 3 it can see.
    let e = call(&mut l.lib, &a, l.piano, false);
    assert!(e.contains("has 3 notes under it"), "{e}");
    // As if Piano were hands-off, word for word.
    let as_hands_off = call(&mut l.lib, &AiAccess::new(Trust::EditsAllowed, [l.locked, hidden], [l.piano]), l.piano, true);
    assert!(as_hands_off.contains("is hands-off"), "{as_hands_off}");
    assert_eq!(call(&mut l.lib, &a, l.piano, true), as_hands_off);
    for rec in [false, true] {
        let e = call(&mut l.lib, &a, solo, rec);
        assert_eq!(e, call(&mut l.lib, &AiAccess::new(Trust::EditsAllowed, [l.locked, hidden], [solo]), solo, rec), "{rec}");
        assert!(!e.contains("under it") && !e.contains("can't change"), "{e}");
    }
    assert!(l.lib.contains(l.locked) && l.lib.contains(hidden) && l.lib.contains(solo));
}
