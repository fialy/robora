//! The AI's Undo across a quit or a crash (ai-undo-survives-restart.md,
//! tests 1–5 and 9): the journal is dropped and loaded from
//! `ai-undo.db`, as a launch does. A temporary library, made-up notes.
use crate::ai_journal::{self, Applying};
use crate::app::Workspace;
use crate::mcp::{Asked, Outcome};
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{DocId, format::markdown};
use serde_json::{Value, json};

const MARKER: &str = "UNDO-FILE-MARKER-41";

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    (ws, cx)
}

fn note(ws: &Entity<Workspace>, title: &str, md: &str, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note(title, None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = markdown::from_markdown(md);
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    })
}

/// The note's body as Markdown, without its title line.
fn md(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> String {
    let all = ws.read_with(cx, |ws, cx| markdown::to_markdown(ws.lib(cx).get(id).unwrap()));
    all.split_once("\n\n").map_or(all.clone(), |(_, body)| body.to_string())
}

/// The AI's call `tool` in the window, in turn `turn`.
fn call(ws: &Entity<Workspace>, turn: Option<u64>, tool: &str, args: Value, cx: &mut VisualTestContext) -> Result<Outcome, String> {
    let _t = Applying::new(turn);
    let out = ws.update_in(cx, |ws, window, cx| ws.apply_call(tool, &args, Asked::No, window, cx));
    cx.run_until_parked();
    out
}

fn write(ws: &Entity<Workspace>, turn: Option<u64>, id: DocId, text: &str, cx: &mut VisualTestContext) {
    let r = call(ws, turn, "write_note", json!({ "id_or_slug": id.0.to_string(), "markdown": text }), cx);
    assert!(matches!(r, Ok(Outcome::Done(_))), "{r:?}");
}

/// A quit or a crash: the list in memory gone, then loaded as at launch.
fn restart() {
    ai_journal::journal().entries.clear();
    ai_journal::as_at_launch();
    ai_journal::load_at_start();
}

/// 1. Edited, restarted, listed, and Undo brings the note back exactly.
#[gpui::test]
fn after_a_restart_the_entry_is_listed_and_undo_puts_it_back(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-restart");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST undo me", "Mine, **as written**.\n\n- one\n- two", cx);
    let before = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().clone());
    write(&ws, Some(ai_journal::new_turn()), id, "Rewritten by the AI.", cx);
    let what = ai_journal::journal().entries.last().unwrap().what.clone();
    restart();
    let listed = ai_journal::journal().entries.iter().find(|e| e.what == what).map(|e| e.id).expect("listed after the restart");
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(listed, cx)).is_some());
    let after = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().clone());
    assert_eq!((&after.title, &after.blocks), (&before.title, &before.blocks), "exactly as before");
    // Undone is kept too.
    restart();
    assert!(ai_journal::journal().entries.iter().find(|e| e.id == listed).unwrap().undone);
}

/// 2. Undo All for a turn after a restart undoes only that turn; a new
/// turn gets a new id and its Undo All leaves the old turns alone.
#[gpui::test]
fn undo_all_after_a_restart_is_only_that_turns(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-turns");
    let (ws, cx) = open(cx);
    let (a, b) = (note(&ws, "SYNC TEST a", "A as it was.", cx), note(&ws, "SYNC TEST b", "B as it was.", cx));
    let (ta, tb) = (ai_journal::new_turn(), ai_journal::new_turn());
    write(&ws, Some(ta), a, "A by the AI.", cx);
    write(&ws, Some(tb), b, "B by the AI.", cx);
    restart();
    assert_eq!(ws.update(cx, |ws, cx| ws.undo_ai_turn(ta, cx)), 1);
    assert_eq!(md(&ws, a, cx).trim(), "A as it was.");
    assert_eq!(md(&ws, b, cx).trim(), "B by the AI.", "the other turn stays");
    let tc = ai_journal::new_turn();
    assert!(tc > ta.max(tb), "a new turn after the stored ones");
    let c = note(&ws, "SYNC TEST c", "C as it was.", cx);
    write(&ws, Some(tc), c, "C by the AI.", cx);
    assert_eq!(ws.update(cx, |ws, cx| ws.undo_ai_turn(tc, cx)), 1);
    assert_eq!(md(&ws, b, cx).trim(), "B by the AI.", "the old turn untouched");
    let ids: Vec<u64> = ai_journal::journal().entries.iter().map(|e| e.id).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids.len(), sorted.len(), "no id taken twice");
}

/// 3. Changed since: AI edit, restart, he edits the same note, Undo: the
/// three-way merge keeps his edit.
#[gpui::test]
fn after_a_restart_undo_keeps_what_he_wrote_since(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-merge");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST merge", "First paragraph.\n\nSecond paragraph.", cx);
    // The AI changes the second paragraph only (its block id kept).
    let second = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks[1].id.0);
    let r = call(&ws, Some(ai_journal::new_turn()), "replace_block", json!({ "id_or_slug": id.0.to_string(), "block": second, "markdown": "Second, by the AI." }), cx);
    assert!(matches!(r, Ok(Outcome::Done(_))), "{r:?}");
    restart();
    // He changes the first.
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let d = sh.library.get_mut(id).unwrap();
            d.blocks[0] = learning_skills_core::Block { id: d.blocks[0].id, ..markdown::from_markdown("First, his.")[0].clone() };
            sh.library.mark_dirty(id);
            crate::persistence::save_changes(&mut sh.library);
        })
    });
    let newest = ai_journal::journal().entries.last().unwrap().id;
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(newest, cx)).is_some());
    let now = md(&ws, id, cx);
    assert!(now.contains("First, his.") && now.contains("Second paragraph.") && !now.contains("by the AI"), "{now}");
}

/// 4. `--mcp-server` while the app is closed (`direct_in`): at the next
/// launch the entry is listed, "while Robora was closed", and Undo works.
#[gpui::test]
fn an_edit_while_the_app_was_closed_is_listed_and_undone(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-closed");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST closed", "Before the server.", cx);
    let conn = crate::persistence::open().unwrap();
    let assets = crate::persistence::assets_dir();
    crate::mcp::direct_in(&conn, &crate::mcp::Ctx { assets: &assets, web_ok: false }, "write_note", &json!({ "id_or_slug": id.0.to_string(), "markdown": "By the server." }), crate::persistence::now())
        .unwrap();
    // The app reads the library again, and its list from the file.
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library = crate::persistence::load().unwrap()));
    restart();
    let e = ai_journal::journal().entries.last().cloned().expect("listed");
    assert!(e.what.ends_with(crate::ai_undo_file::WHILE_CLOSED), "{}", e.what);
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(e.id, cx)).is_some());
    assert_eq!(md(&ws, id, cx).trim(), "Before the server.");
}

/// 5. Deleted for good (Deleted Notes off): the file holds none of its
/// text, and its entry can't be undone.
#[gpui::test]
fn a_note_deleted_for_good_leaves_the_undo_list(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-for-good");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let id = note(&ws, "SYNC TEST gone", &format!("{MARKER} before"), cx);
    write(&ws, Some(ai_journal::new_turn()), id, &format!("{MARKER} after"), cx);
    let entry = ai_journal::journal().entries.last().unwrap().id;
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(id, Some(1), window, cx));
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(id)));
    let f = crate::ai_undo_file::path();
    for p in [f.clone(), f.with_file_name("ai-undo.db-wal")] {
        let bytes = std::fs::read(&p).unwrap_or_default();
        assert!(!bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()), "{} holds its text", p.display());
    }
    restart();
    let e = ai_journal::journal().entries.iter().find(|e| e.id == entry).cloned().unwrap();
    assert!(!e.can_undo());
    assert!(e.what.contains(crate::ai_undo_file::GONE_FOR_GOOD), "{}", e.what);
}

/// 9. No tool reads the file: with its entries holding a marker the
/// library no longer has, every tool's answer and `get_context` lack it.
#[gpui::test]
fn no_tool_reads_the_undo_list(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-no-tool");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST read", &format!("{MARKER} only in the old text"), cx);
    write(&ws, Some(ai_journal::new_turn()), id, "Plain words now.", cx);
    restart();
    let raw = std::fs::read(crate::ai_undo_file::path()).unwrap_or_default();
    let wal = std::fs::read(crate::ai_undo_file::path().with_file_name("ai-undo.db-wal")).unwrap_or_default();
    assert!([raw, wal].iter().any(|b| b.windows(MARKER.len()).any(|w| w == MARKER.as_bytes())), "the file holds the marker, so the check bites");
    let s = id.0.to_string();
    let block = ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks[0].id.0);
    let calls: Vec<(&str, Value)> = vec![
        ("list_notes", json!({})),
        ("read_note", json!({ "id_or_slug": s })),
        ("search", json!({ "query": MARKER })),
        ("search", json!({ "query": "only in the old text" })),
        ("get_context", json!({})),
        ("list_commands", json!({})),
        ("view_image", json!({ "id_or_slug": s })),
        ("append_to_note", json!({ "id_or_slug": s, "markdown": "more" })),
        ("insert_after_block", json!({ "id_or_slug": s, "block": block, "markdown": "after" })),
        ("replace_block", json!({ "id_or_slug": s, "block": block, "markdown": "replaced" })),
        ("create_note", json!({ "title": "SYNC TEST made" })),
        ("add_svg", json!({ "note": s, "svg": "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>" })),
        ("add_page", json!({ "note": s, "title": "SYNC TEST page", "html": "<!DOCTYPE html><title>SYNC TEST page</title><p>made up</p>" })),
        ("run_command", json!({ "id": "note.rename", "args": { "note": s, "title": "SYNC TEST renamed" } })),
        ("write_note", json!({ "id_or_slug": s, "markdown": "written" })),
        ("delete_note", json!({ "id_or_slug": s })),
    ];
    for name in crate::mcp::TOOLS {
        assert!(calls.iter().any(|(t, _)| t == name) || *name == crate::attachments::TOOL, "{name}: add it to this test");
    }
    for (tool, args) in calls {
        let out = format!("{:?}", call(&ws, None, tool, args, cx));
        assert!(!out.contains(MARKER), "{tool} read the undo list: {out}");
    }
}

/// 5, through Deleted Notes: deleted, then emptied: the file holds none
/// of its text, and its entry can't be undone.
#[gpui::test]
fn a_note_emptied_from_deleted_notes_leaves_the_undo_list(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-emptied");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST emptied", &format!("{MARKER} before"), cx);
    write(&ws, Some(ai_journal::new_turn()), id, &format!("{MARKER} after"), cx);
    let entry = ai_journal::journal().entries.last().unwrap().id;
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(id, Some(1), window, cx));
    cx.run_until_parked();
    let held = || {
        let f = crate::ai_undo_file::path();
        [f.clone(), f.with_file_name("ai-undo.db-wal")].iter().any(|p| std::fs::read(p).unwrap_or_default().windows(MARKER.len()).any(|w| w == MARKER.as_bytes()))
    };
    assert!(held(), "in Deleted Notes, its Undo is kept");
    // Empty hides what Deleted Notes shows as he presses it (69d19e7).
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.empty_trash(window, cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Empty");
    cx.run_until_parked();
    assert!(!held(), "emptied: its text is out of the file");
    restart();
    let e = ai_journal::journal().entries.iter().find(|e| e.id == entry).cloned().unwrap();
    assert!(!e.can_undo());
}

/// 5, Empty answered after the list changed (`Emptied::Changed`): nothing
/// is hidden, so nothing is let go. A note deleted while the question is
/// open makes the answer Changed; the note Deleted Notes showed keeps its
/// AI Undo text in the file, and its entry stays listed.
#[gpui::test]
fn an_empty_that_hid_nothing_keeps_the_undo_list(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-empty-changed");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST shown", &format!("{MARKER} before"), cx);
    write(&ws, Some(ai_journal::new_turn()), id, &format!("{MARKER} after"), cx);
    let other = note(&ws, "SYNC TEST not shown", "SYNC TEST words", cx);
    ws.update_in(cx, |ws, window, cx| ws.delete_doc_now(id, Some(1), window, cx));
    cx.run_until_parked();
    let held = || {
        let f = crate::ai_undo_file::path();
        [f.clone(), f.with_file_name("ai-undo.db-wal")].iter().any(|p| std::fs::read(p).unwrap_or_default().windows(MARKER.len()).any(|w| w == MARKER.as_bytes()))
    };
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.empty_trash(window, cx));
    cx.run_until_parked();
    // Deleted while the question is open: Deleted Notes didn't show it.
    std::thread::sleep(std::time::Duration::from_millis(5));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            sh.library.remove(other);
            crate::persistence::save_changes(&mut sh.library);
        })
    });
    cx.simulate_prompt_answer("Empty");
    cx.run_until_parked();
    let said = ws.read_with(cx, |ws, _| ws.trash_panel.note.clone());
    assert_eq!(said.as_deref(), Some(crate::app::EMPTY_CHANGED), "the answer was Changed");
    assert!(held(), "nothing was emptied: its Undo is kept");
    assert!(ai_journal::journal().entries.iter().any(|e| e.notes.iter().any(|t| t.id == id)), "and listed");
}

/// Follow-up 4: a newer version's file at launch is left as it is, the
/// line is said once, and this session's AI edits aren't written into it
/// (their Undo works in memory, as before the file).
#[gpui::test]
fn a_newer_versions_file_is_left_alone_for_the_session(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-newer");
    let (ws, cx) = open(cx);
    let f = crate::ai_undo_file::path();
    let c = rusqlite::Connection::open(&f).unwrap();
    c.execute_batch("PRAGMA user_version = 9; CREATE TABLE later(x TEXT); INSERT INTO later VALUES ('SYNC TEST newer');").unwrap();
    drop(c);
    let before = std::fs::read(&f).unwrap();
    restart();
    assert_eq!(ai_journal::take_load_notice().as_deref(), Some(crate::ai_undo_file::NEWER));
    assert_eq!(ai_journal::take_load_notice(), None, "said once");
    let id = note(&ws, "SYNC TEST newer edit", "Before.", cx);
    write(&ws, Some(ai_journal::new_turn()), id, "After.", cx);
    assert_eq!(std::fs::read(&f).unwrap(), before, "the newer version's file untouched");
    let e = ai_journal::journal().entries.last().unwrap().id;
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(e, cx)).is_some());
    assert_eq!(md(&ws, id, cx).trim(), "Before.", "Undo in memory still works");
    ai_journal::as_at_launch();
}

/// The AI edits N, then deletes N with Deleted Notes off: for good, as
/// a delete of yours would be. N's text is in neither the list nor the
/// file (pages and log), and another note's entry is untouched.
#[gpui::test]
fn the_ais_delete_with_deleted_notes_off_clears_its_earlier_edits(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-ai-deletes");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let n = note(&ws, "SYNC TEST ai deletes", &format!("{MARKER} before"), cx);
    let other = note(&ws, "SYNC TEST other", "OTHER-UNDO-WORDS here", cx);
    write(&ws, Some(ai_journal::new_turn()), n, &format!("{MARKER} after"), cx);
    write(&ws, Some(ai_journal::new_turn()), other, "Other, by the AI.", cx);
    let r = ws.update_in(cx, |ws, window, cx| {
        let _t = Applying::new(Some(ai_journal::new_turn()));
        ws.apply_call("delete_note", &json!({ "id_or_slug": n.0.to_string() }), Asked::Yes, window, cx)
    });
    cx.run_until_parked();
    assert!(matches!(r, Ok(Outcome::Done(_))), "{r:?}");
    assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(n)));
    let holds = |s: &str| {
        let f = crate::ai_undo_file::path();
        [f.clone(), f.with_file_name("ai-undo.db-wal")].iter().any(|p| std::fs::read(p).unwrap_or_default().windows(s.len()).any(|w| w == s.as_bytes()))
    };
    assert!(!holds(MARKER), "N's text is out of the file");
    assert!(ai_journal::journal().entries.iter().all(|e| e.notes.iter().all(|t| t.id != n)), "and out of the list");
    assert!(holds("OTHER-UNDO-WORDS"), "the other note's Undo stays");
    let o = ai_journal::journal().entries.iter().find(|e| e.notes.iter().any(|t| t.id == other)).map(|e| e.id).unwrap();
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(o, cx)).is_some());
}

/// The same with Deleted Notes on: N is in Deleted Notes, and its earlier
/// edits stay until it's emptied.
#[gpui::test]
fn the_ais_delete_with_deleted_notes_on_keeps_its_earlier_edits(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-ai-deletes-on");
    let (ws, cx) = open(cx);
    let n = note(&ws, "SYNC TEST ai deletes on", &format!("{MARKER} before"), cx);
    write(&ws, Some(ai_journal::new_turn()), n, &format!("{MARKER} after"), cx);
    let r = ws.update_in(cx, |ws, window, cx| ws.apply_call("delete_note", &json!({ "id_or_slug": n.0.to_string() }), Asked::Yes, window, cx));
    cx.run_until_parked();
    assert!(matches!(r, Ok(Outcome::Done(_))), "{r:?}");
    assert!(!ws.read_with(cx, |ws, cx| ws.lib(cx).contains(n)));
    let f = crate::ai_undo_file::path();
    let held = [f.clone(), f.with_file_name("ai-undo.db-wal")].iter().any(|p| std::fs::read(p).unwrap_or_default().windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    assert!(held, "in Deleted Notes: kept until Empty");
}

/// The leftover (step 8) can't happen today, and this pins it: the AI's
/// `delete_note` through `--mcp-server` while the app is closed is never
/// done (a delete always asks, and the closed path can't ask), so nothing
/// is deleted and its earlier entries keep their text. If a change ever
/// lets that delete through, this fails: then, with Deleted Notes off, it
/// must strip the note's entries as `forget_for_good` does.
#[gpui::test]
fn the_ais_delete_while_closed_is_never_done_so_its_entries_stay(cx: &mut TestAppContext) {
    let _g = crate::persistence::held_test_dir("ai-undo-closed-deletes");
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let n = note(&ws, "SYNC TEST closed deletes", &format!("{MARKER} before"), cx);
    write(&ws, Some(ai_journal::new_turn()), n, &format!("{MARKER} in the app"), cx);
    let conn = crate::persistence::open().unwrap();
    let assets = crate::persistence::assets_dir();
    let r = crate::mcp::direct_in(&conn, &crate::mcp::Ctx { assets: &assets, web_ok: false }, "delete_note", &json!({ "id_or_slug": n.0.to_string(), "recursive": true }), crate::persistence::now());
    assert_eq!(r.unwrap_err(), crate::mcp::OPEN_THE_APP);
    assert!(crate::persistence::load().unwrap().contains(n), "nothing deleted");
    ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library = crate::persistence::load().unwrap()));
    restart();
    let e = ai_journal::journal().entries.iter().find(|e| e.notes.iter().any(|t| t.id == n)).map(|e| e.id).expect("its entry stays");
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_entry(e, cx)).is_some());
    assert!(md(&ws, n, cx).contains("before"));
}
