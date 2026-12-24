//! The AI's lock and question in a whole `Workspace`, on a temporary
//! library (`persistence::TestDir`): never the real one.

use super::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;
use serde_json::json;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn locked() -> std::collections::HashSet<DocId> {
    let mut out = Default::default();
    crate::persistence::with_conn(|c| out = crate::ai_lock_ui::locked_in(c));
    out
}

/// The sidebar's "New child" on a locked note, clicked: the new note is
/// locked too (`ai_lock_ui::after_create` in `add_child_in_place`).
#[gpui::test]
fn a_new_child_made_from_the_row_menu_of_a_locked_note_is_locked(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-lock-new-child");
    let (ws, cx) = open(cx);
    let parent = ws.read_with(cx, |ws, cx| ws.lib(cx).roots()[0]);
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[parent], true).unwrap();
    });
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.row_menu = Some(crate::sidebar::RowMenu {
            row: crate::sidebar::RowKey::Doc(parent, crate::sidebar::Slot::Tree),
            pos: gpui::point(gpui::px(120.), gpui::px(120.)),
            corner: gpui::Anchor::TopLeft,
        });
        cx.notify();
    });
    cx.run_until_parked();
    let open = ws.read_with(cx, |ws, _| ws.current);
    click(cx, "row-menu-new-child");
    let child = ws.read_with(cx, |ws, cx| {
        // Added in place: named in its row, the open note left as it was.
        let id = ws.renaming.expect("the new note is being named");
        assert_eq!(ws.current, open, "not opened");
        assert_eq!(ws.lib(cx).parent(id), Some(parent), "made under the locked note");
        id
    });
    assert!(locked().contains(&child), "the new child starts locked");
}

/// A question from the AI (a delete) shows the card and nothing else: the
/// open note, the tabs and the window's state stay as they were.
#[gpui::test]
fn a_question_changes_nothing_but_the_card(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-ask-nothing-else");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    // Another note opened in a second tab, the first one active again.
    let other = ws.read_with(cx, |ws, cx| {
        let first = ws.current.unwrap();
        let lib = ws.lib(cx);
        lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(lib.children(r).iter().copied())).find(|&id| id != first).unwrap()
    });
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    let before = ws.read_with(cx, |ws, _| (ws.current, ws.tabs.active(), ws.tabs.len()));
    cx.deactivate_window();
    // The bridge's own steps for a call (`start_mcp_bridge`'s loop).
    // A note with nothing under it, not the open one.
    let target = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut all: Vec<DocId> = lib.roots().to_vec();
        let mut i = 0;
        while i < all.len() {
            all.extend_from_slice(lib.children(all[i]));
            i += 1;
        }
        all.into_iter().find(|&id| lib.children(id).is_empty() && Some(id) != ws.current).unwrap()
    });
    let (tx, rx) = std::sync::mpsc::channel();
    let args = json!({ "id_or_slug": target.0.to_string() });
    let res = ws.update(cx, |ws, cx| ws.apply_tool_call("delete_note", &args, crate::mcp_bridge::asked_now(), cx));
    let call = crate::mcp_bridge::Call::new("delete_note", args, tx);
    let shown = format!("{:?}", res.as_ref().map(|_| ()));
    let id = crate::mcp_bridge::deliver(call, res).unwrap_or_else(|| panic!("a delete asks: {shown}"));
    ws.update(cx, |ws, cx| ws.question_came(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("ai-ask-card").is_some(), "the card shows");
    assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.tabs.active(), ws.tabs.len())), before, "the open note and the tabs are as they were");
    assert_eq!(cx.update(|_, cx| cx.active_window()), None, "the app stays in the background");
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(target).is_some()), "nothing deleted while it asks");
    crate::ai_ask::settle(id, crate::ai_ask::Answer::Keep, |_, _| unreachable!());
    assert!(rx.recv().unwrap().is_ok());
}

/// The actions run through the command list as before (⌘T, ⌘1, ⌃Tab);
/// the AI can switch tabs but not close the window, and a bad argument
/// changes nothing.
#[gpui::test]
fn actions_run_their_commands_and_the_ai_is_held_to_its_list(cx: &mut TestAppContext) {
    use crate::app::commands::By;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("commands-tabs");
    let (ws, cx) = open(cx);
    let tabs = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| (ws.tabs.len(), ws.tabs.active()));
    cx.dispatch_action(crate::app::NewTab);
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.search_new_tab), "⌘T: search, for a new tab");
    ws.update_in(cx, |ws, window, cx| {
        ws.search_new_tab = false;
        let first = ws.current.unwrap();
        let other = ws.lib(cx).children(first).first().copied().or_else(|| ws.lib(cx).roots().iter().copied().find(|&r| r != first)).unwrap();
        ws.open_in_new_tab(other, false, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), (2, 1), "a second tab, active");
    cx.dispatch_action(crate::app::GoToTab1);
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), (2, 0), "⌘1");
    cx.dispatch_action(crate::app::NextTab);
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), (2, 1), "⌃Tab");
    ws.update_in(cx, |ws, window, cx| {
        assert!(ws.run_command("tab.go", &json!({ "n": 1 }), By::Ai, window, cx).is_ok());
        assert!(ws.run_command("tab.go", &json!({ "n": 7 }), By::Ai, window, cx).is_ok(), "a tab that isn't there: nothing happens");
        assert!(ws.run_command("tab.go", &json!({ "n": "2" }), By::Ai, window, cx).is_err());
        assert!(ws.run_command("window.close", &json!({}), By::Ai, window, cx).is_err());
        assert!(ws.run_command("app.settings", &json!({}), By::Ai, window, cx).is_err());
    });
    cx.run_until_parked();
    assert_eq!(tabs(&ws, cx), (2, 0));
    assert!(ws.read_with(cx, |ws, _| !ws.settings.open), "Settings stayed shut");
}

fn blocks_of(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> Vec<learning_skills_core::Block> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks.clone())
}

fn write(ws: &Entity<Workspace>, id: DocId, md: &str, cx: &mut VisualTestContext) {
    let args = json!({ "id_or_slug": id.0.to_string(), "markdown": md });
    let r = ws.update(cx, |ws, cx| ws.apply_tool_call("write_note", &args, crate::mcp::Asked::No, cx));
    assert!(matches!(r, Ok(crate::mcp::Outcome::Done(_))), "{:?}", r.map(|_| ()));
    cx.run_until_parked();
}

/// The AI rewrites the open note; ⌘Z in the note takes it back exactly
/// (the same blocks and ids, saved), and ⇧⌘Z does it again.
#[gpui::test]
fn cmd_z_in_the_note_undoes_the_ais_edit(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-undo-cmd-z");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let before = blocks_of(&ws, id, cx);
    write(&ws, id, "Rewritten by the assistant.", cx);
    let after = blocks_of(&ws, id, cx);
    assert_ne!(after, before);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.clone()), after, "the note shows it");
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.dispatch_action(crate::editor::Undo);
    ws.update(cx, |ws, cx| ws.save_current(cx));
    cx.run_until_parked();
    assert_eq!(blocks_of(&ws, id, cx), before, "the same blocks and ids, saved to the library");
    cx.dispatch_action(crate::editor::Redo);
    ws.update(cx, |ws, cx| ws.save_current(cx));
    cx.run_until_parked();
    assert_eq!(blocks_of(&ws, id, cx), after);
}

/// The AI's edit to the open note, taken back by the right-click menu's
/// Undo exactly as ⌘Z takes it back (`undo-in-menus.md` test 4); the AI
/// panel's own Undo for it is as it was (not marked undone, still there).
#[gpui::test]
fn the_right_click_undo_takes_back_the_ais_edit_as_cmd_z_does(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-undo-menu");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let before = blocks_of(&ws, id, cx);
    write(&ws, id, "Rewritten by the assistant.", cx);
    let journal = || crate::ai_journal::journal().entries.iter().map(|e| (e.id, e.undone)).collect::<Vec<_>>();
    let rows = journal();
    assert!(!rows.is_empty(), "the AI panel has its row");
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    let first = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].id);
    let p = ws.read_with(cx, |ws, cx| ws.editor.read(cx).text_cache.borrow().get(&first).expect("laid out").rects_for(0..2)[0].center());
    cx.simulate_mouse_move(p, None, gpui::Modifiers::none());
    cx.simulate_mouse_down(p, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(p, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    click(cx, "ctx-undo");
    ws.update(cx, |ws, cx| ws.save_current(cx));
    cx.run_until_parked();
    assert_eq!(blocks_of(&ws, id, cx), before, "taken back, as ⌘Z does");
    assert_eq!(journal(), rows, "the AI panel's own Undo unchanged");
}

/// Only deleting a note asks (the owner, 2026-12-21). Emptying one is an
/// edit: at "Edits allowed" it goes ahead, and the AI's Undo brings the
/// text back.
#[gpui::test]
fn emptying_a_note_goes_ahead_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-empty-undo");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    write(&ws, id, &"A long note of his own. ".repeat(20), cx);
    let before = blocks_of(&ws, id, cx);
    crate::ai_journal::journal().entries.clear();
    write(&ws, id, "", cx);
    assert!(blocks_of(&ws, id, cx).iter().all(|b| b.text.text.is_empty()), "emptied, not asked about");
    cx.dispatch_action(crate::app::UndoAiAction);
    cx.run_until_parked();
    assert_eq!(blocks_of(&ws, id, cx), before);
}

/// The AI changes a note that isn't open; the AI's Undo (the command)
/// puts it back exactly. With nothing left to undo, it says so.
#[gpui::test]
fn the_ai_undo_command_takes_back_a_change_to_a_note_not_open(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-undo-other");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    let (ws, cx) = open(cx);
    let other = ws.read_with(cx, |ws, cx| {
        let cur = ws.current.unwrap();
        crate::ai_journal::tests::all(ws.lib(cx)).into_iter().find(|&id| id != cur).unwrap()
    });
    let before = blocks_of(&ws, other, cx);
    write(&ws, other, "Changed by the assistant.", cx);
    assert_ne!(blocks_of(&ws, other, cx), before);
    cx.dispatch_action(crate::app::UndoAiAction);
    cx.run_until_parked();
    assert_eq!(blocks_of(&ws, other, cx), before);
    // Saved: a fresh read of the library has it too.
    let lib = crate::persistence::load().unwrap();
    assert_eq!(lib.get(other).unwrap().blocks, before);
    assert!(ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).is_none(), "nothing left");
}

/// You typed in the open note after the AI's edit: undoing the AI keeps
/// what you typed.
#[gpui::test]
fn undoing_the_ai_keeps_what_you_typed_since(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-undo-merge");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    write(&ws, id, "first\n\nsecond", cx);
    write(&ws, id, "first\n\nsecond, by the assistant", cx);
    // You: a word at the end of the first paragraph.
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b, offset: 5 }));
            ed.core.insert(" (mine)");
        });
        ws.save_current(cx);
    });
    ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).expect("an action to undo");
    cx.run_until_parked();
    let md = ws.read_with(cx, |ws, cx| learning_skills_core::format::markdown::to_markdown(ws.lib(cx).get(id).unwrap()));
    assert!(md.contains("first (mine)"), "yours stays: {md}");
    assert!(md.contains("second") && !md.contains("by the assistant"), "the AI's goes: {md}");
    assert_eq!(ws.read_with(cx, |ws, cx| learning_skills_core::format::markdown::to_markdown(&ws.editor.read(cx).core.doc)), md, "the note shows it");
}

fn call(ws: &Entity<Workspace>, tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> Result<crate::mcp::Outcome, String> {
    let r = ws.update_in(cx, |ws, window, cx| ws.apply_call(tool, &args, crate::mcp_bridge::asked_now(), window, cx));
    cx.run_until_parked();
    r
}

fn text(r: Result<crate::mcp::Outcome, String>) -> String {
    match r {
        Ok(crate::mcp::Outcome::Done(parts)) => parts[0]["text"].as_str().unwrap().to_string(),
        other => panic!("{other:?}"),
    }
}

fn all_notes(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<DocId> {
    ws.read_with(cx, |ws, cx| crate::ai_journal::tests::all(ws.lib(cx)))
}

/// `get_context` in a window: the open note and its tabs; a locked note
/// in a tab is only "a locked note", its title nowhere.
#[gpui::test]
fn get_context_tells_what_the_window_shows_and_never_a_locked_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-get-context");
    let (ws, cx) = open(cx);
    let (first, other) = ws.read_with(cx, |ws, cx| {
        let first = ws.current.unwrap();
        (first, crate::ai_journal::tests::all(ws.lib(cx)).into_iter().find(|&id| id != first).unwrap())
    });
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    let other_title = ws.read_with(cx, |ws, cx| ws.lib(cx).get(other).unwrap().title.text.clone());
    assert!(!other_title.is_empty());
    let c: serde_json::Value = serde_json::from_str(&text(call(&ws, "get_context", json!({}), cx))).unwrap();
    let active = ws.read_with(cx, |ws, _| ws.current.unwrap());
    assert_eq!(c["note"]["id"], active.0);
    assert_eq!(c["tabs"].as_array().unwrap().len(), 2);
    assert!(c.to_string().contains(&other_title));
    // Locked: gone from the answer.
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[other], true).unwrap();
    });
    let c = text(call(&ws, "get_context", json!({}), cx));
    assert!(!c.contains(&other_title), "{c}");
    assert!(c.contains(crate::ai_context::LOCKED_TAB));
    let _ = first;
}

/// `run_command` acts in the window: the next tab; one the AI may not
/// run (closing the window) does nothing.
#[gpui::test]
fn run_command_moves_around_in_the_window_and_not_past_its_list(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-run-command");
    let (ws, cx) = open(cx);
    let other = ws.read_with(cx, |ws, cx| {
        let first = ws.current.unwrap();
        crate::ai_journal::tests::all(ws.lib(cx)).into_iter().find(|&id| id != first).unwrap()
    });
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    let before = ws.read_with(cx, |ws, _| ws.tabs.active());
    assert_eq!(text(call(&ws, "run_command", json!({ "id": "tab.next" }), cx)), "Done: Next tab.");
    assert_ne!(ws.read_with(cx, |ws, _| ws.tabs.active()), before);
    let e = call(&ws, "run_command", json!({ "id": "window.close" }), cx).unwrap_err();
    assert!(e.contains("for the user only"), "{e}");
    assert!(cx.update(|window, _| window.window_handle()).update(cx, |_, _, _| ()).is_ok(), "the window is still open");
}

/// "New note" from the AI at "Ask each time": the card asks, nothing is
/// made until Allow is clicked; then it's made, and the AI's Undo takes it
/// back. At "Nothing" it's refused.
#[gpui::test]
fn a_new_note_from_the_ai_follows_the_trust_level(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-note-new-trust");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    let (ws, cx) = open(cx);
    let n = all_notes(&ws, cx).len();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "read_only");
    assert!(call(&ws, "run_command", json!({ "id": "note.new" }), cx).unwrap_err().contains("may only read"));
    assert_eq!(all_notes(&ws, cx).len(), n);
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "ask");
    let args = json!({ "id": "note.new" });
    let res = call(&ws, "run_command", args.clone(), cx);
    assert!(matches!(res, Ok(crate::mcp::Outcome::Ask(_))), "{:?}", res.as_ref().map(|_| ()));
    let (tx, rx) = std::sync::mpsc::channel();
    crate::mcp_bridge::deliver(crate::mcp_bridge::Call::new("run_command", args, tx), res).expect("parked");
    ws.update(cx, |ws, cx| ws.question_came(cx));
    cx.run_until_parked();
    assert_eq!(all_notes(&ws, cx).len(), n, "nothing made while it asks");
    click(cx, "ai-ask-yes");
    let reply = rx.recv().unwrap().unwrap();
    assert!(reply[0]["text"].as_str().unwrap().starts_with("Made a new, empty note"), "{reply:?}");
    let all = all_notes(&ws, cx);
    assert_eq!(all.len(), n + 1);
    let made = ws.read_with(cx, |ws, _| ws.current.unwrap());
    assert!(all.contains(&made));
    ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).expect("an action to undo");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(made).is_none()), "the AI's Undo takes it back");
}

/// "New note" from the AI makes and shows the note but takes no focus:
/// the caret stays where you were typing, no rename starts. From you
/// (⌘N), the caret goes to its title as before.
#[gpui::test]
fn a_new_note_from_the_ai_leaves_the_focus_where_it_was(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-note-new-focus");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    let before = cx.update(|window, cx| window.focused(cx));
    assert!(before.is_some());
    let r = call(&ws, "run_command", json!({ "id": "note.new" }), cx);
    assert!(text(r).starts_with("Made a new, empty note"));
    let made = ws.read_with(cx, |ws, _| ws.current.unwrap());
    assert_eq!(cx.update(|window, cx| window.focused(cx)), before, "the focus is where it was");
    assert_eq!(ws.read_with(cx, |ws, _| ws.renaming), None, "no rename started");
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(made).is_some()));
    // You: the caret goes to the title.
    ws.update_in(cx, |ws, window, cx| ws.run_command("note.new", &serde_json::Value::Null, crate::app::commands::By::User, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.renaming.is_some()));
    assert_ne!(cx.update(|window, cx| window.focused(cx)), before);
}

/// The open note's first block, with the editor's caret put at `offset`
/// in it.
fn caret_at(ws: &Entity<Workspace>, offset: usize, cx: &mut VisualTestContext) -> learning_skills_core::BlockId {
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let b = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b, offset }));
            b
        })
    })
}

fn first_text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (String, String) {
    ws.read_with(cx, |ws, cx| {
        let id = ws.current.unwrap();
        (ws.editor.read(cx).core.doc.blocks[0].text.text.clone(), ws.lib(cx).get(id).unwrap().blocks[0].text.text.clone())
    })
}

/// The AI inserts at your cursor in the open note: it shows and is saved;
/// ⌘Z takes it back in one step; the AI's Undo would too.
#[gpui::test]
fn the_ai_inserts_at_your_cursor_and_cmd_z_takes_it_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-edit-at-cursor");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    write(&ws, id, "Hello world", cx);
    crate::ai_journal::journal().entries.clear();
    caret_at(&ws, 6, cx);
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    let r = call(&ws, "run_command", json!({ "id": "edit.insert_at_cursor", "args": { "markdown": "big " } }), cx);
    assert_eq!(text(r), "Inserted at the cursor.");
    assert_eq!(first_text(&ws, cx), ("Hello big world".into(), "Hello big world".into()), "shown and saved");
    assert_eq!(crate::ai_journal::journal().entries.len(), 1, "one action for the AI's Undo");
    cx.dispatch_action(crate::editor::Undo);
    ws.update(cx, |ws, cx| ws.save_current(cx));
    assert_eq!(first_text(&ws, cx), ("Hello world".into(), "Hello world".into()));
}

/// The open note is hands-off, or locked: the edit is refused and nothing
/// changes. At "Ask each time", it waits for Allow, then goes in at the
/// cursor.
#[gpui::test]
fn an_edit_where_you_are_follows_the_open_note_s_marks_and_the_trust_level(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-edit-marks");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, cx) = open(cx);
    let id = ws.read_with(cx, |ws, _| ws.current.unwrap());
    write(&ws, id, "Hello world", cx);
    caret_at(&ws, 0, cx);
    let args = json!({ "id": "edit.insert_at_cursor", "args": { "markdown": "X" } });
    crate::persistence::with_conn(|c| {
        crate::ai_lock::set_in(c, crate::ai_lock::List::HandsOff, &[id], true).unwrap();
    });
    let e = call(&ws, "run_command", args.clone(), cx).unwrap_err();
    assert!(e.contains("hands-off"), "{e}");
    crate::persistence::with_conn(|c| {
        crate::ai_lock::set_in(c, crate::ai_lock::List::HandsOff, &[id], false).unwrap();
    });
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[id], true).unwrap();
    });
    let e = call(&ws, "run_command", args.clone(), cx).unwrap_err();
    assert_eq!(e, "no such note");
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[id], false).unwrap();
    });
    assert_eq!(first_text(&ws, cx).0, "Hello world", "nothing changed");
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "ask");
    let res = call(&ws, "run_command", args.clone(), cx);
    let Ok(crate::mcp::Outcome::Ask(q)) = &res else { panic!("{:?}", res.map(|_| ())) };
    assert!(q.contains("where your cursor is"), "{q}");
    let (tx, rx) = std::sync::mpsc::channel();
    crate::mcp_bridge::deliver(crate::mcp_bridge::Call::new("run_command", args, tx), res).expect("parked");
    ws.update(cx, |ws, cx| ws.question_came(cx));
    cx.run_until_parked();
    assert_eq!(first_text(&ws, cx).0, "Hello world", "nothing while it asks");
    click(cx, "ai-ask-yes");
    assert!(rx.recv().unwrap().is_ok());
    assert_eq!(first_text(&ws, cx), ("XHello world".into(), "XHello world".into()));
}

/// Two notes besides the open one: `child` under `parent`, the parent
/// folded in the sidebar; saved.
fn parent_and_child(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId) {
    let ids = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            cx.notify();
            let p = sh.library.create_note("Parent for the AI", None).unwrap();
            let c = sh.library.create_note("Child for the AI", Some(p)).unwrap();
            sh.library.get_mut(c).unwrap().blocks = learning_skills_core::format::markdown::from_markdown("one\n\ntwo\n\nthree");
            sh.library.mark_dirty(c);
            sh.collapsed.insert(p);
            crate::persistence::save_changes(&mut sh.library);
            (p, c)
        })
    });
    cx.run_until_parked();
    ids
}

fn run(ws: &Entity<Workspace>, id: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> Result<crate::mcp::Outcome, String> {
    call(ws, "run_command", json!({ "id": id, "args": args }), cx)
}

fn no_focus(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.blur(cx));
    assert_eq!(cx.update(|window, cx| window.focused(cx)), None);
}

/// The AI opens a note here and in a new tab; your focus stays where it
/// was (here: nowhere), though opening would put it in the editor. A
/// locked note doesn't open.
#[gpui::test]
fn the_ai_opens_notes_without_taking_your_focus(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-note-open");
    let (ws, cx) = open(cx);
    let (parent, child) = parent_and_child(&ws, cx);
    no_focus(cx);
    assert_eq!(text(run(&ws, "note.open", json!({ "note": child.0.to_string() }), cx)), "Opened \u{201C}Child for the AI\u{201D}.");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(child));
    assert_eq!(cx.update(|window, cx| window.focused(cx)), None, "your focus didn't move");
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    run(&ws, "note.open", json!({ "note": parent.0.to_string(), "where": "new_tab" }), cx).unwrap();
    assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.tabs.len())), (Some(parent), tabs + 1));
    assert_eq!(cx.update(|window, cx| window.focused(cx)), None);
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[child], true).unwrap();
    });
    assert!(run(&ws, "note.open", json!({ "note": child.0.to_string() }), cx).unwrap_err().starts_with("no such note"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(parent), "nothing opened");
}

/// `sidebar.reveal`: the sidebar on the notes, the parent unfolded, the
/// row highlighted; the open note stays.
#[gpui::test]
fn the_ai_shows_a_note_in_the_sidebar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-sidebar-reveal");
    let (ws, cx) = open(cx);
    let (parent, child) = parent_and_child(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = false;
        ws.set_sidebar_tab(crate::sidebar::SidebarTab::Study, cx);
    });
    let open_before = ws.read_with(cx, |ws, _| ws.current);
    run(&ws, "sidebar.reveal", json!({ "note": child.0.to_string() }), cx).unwrap();
    ws.read_with(cx, |ws, cx| {
        assert!(ws.sidebar_open);
        assert_eq!(ws.sidebar_tab, crate::sidebar::SidebarTab::Notes);
        assert!(!ws.sh(cx).collapsed.contains(&parent), "its parent unfolded");
        assert_eq!(ws.sidebar_highlight, Some(child));
        assert_eq!(ws.current, open_before, "the open note stays");
    });
}

/// `show.highlight` lights the blocks up, and `show.scroll_to` one,
/// without moving your caret; a block that isn't in the note opens
/// nothing.
#[gpui::test]
fn the_ai_lights_up_blocks_and_leaves_your_caret(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-show-highlight");
    let (ws, cx) = open(cx);
    let (_, child) = parent_and_child(&ws, cx);
    let n = |id: DocId| id.0.to_string();
    // A block that isn't in it: refused, nothing opened.
    let before = ws.read_with(cx, |ws, _| ws.current);
    assert!(run(&ws, "show.highlight", json!({ "note": n(child), "blocks": ["77"] }), cx).unwrap_err().contains("no such block"));
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), before);
    // It opens the note, then lights two of its blocks.
    let blocks: Vec<_> = ws.read_with(cx, |ws, cx| ws.lib(cx).get(child).unwrap().blocks.iter().map(|b| b.id).collect());
    let r = run(&ws, "show.highlight", json!({ "note": n(child), "blocks": [blocks[1].0.to_string(), blocks[2].0.to_string(), "77"] }), cx);
    assert_eq!(text(r), "Lit up 2 blocks in \u{201C}Child for the AI\u{201D}; 1 weren't in it.");
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        assert_eq!(ws.current, Some(child));
        assert!(ed.flash_of(blocks[1]) > 0. && ed.flash_of(blocks[2]) > 0.);
        assert_eq!(ed.flash_of(blocks[0]), 0.);
    });
    // Your caret, put in the first block, stays there through a scroll.
    let caret = learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: blocks[0], offset: 2 });
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = Some(caret)));
    run(&ws, "show.scroll_to", json!({ "note": n(child), "block": blocks[2].0.to_string() }), cx).unwrap();
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        assert_eq!(ed.core.sel, Some(caret), "your caret didn't move");
        assert!(ed.flash_of(blocks[2]) > 0.);
    });
}

/// `search.open` with a query: search shows its results; the keys stay
/// where they were.
#[gpui::test]
fn the_ai_opens_search_with_a_query(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-search-open");
    let (ws, cx) = open(cx);
    parent_and_child(&ws, cx);
    no_focus(cx);
    run(&ws, "search.open", json!({ "query": "Child for the" }), cx).unwrap();
    ws.read_with(cx, |ws, cx| {
        assert!(ws.search.open);
        assert_eq!(ws.search.field.read(cx).text(), "Child for the");
        assert!(ws.search.results.iter().any(|r| ws.lib(cx).get(r.id).is_some_and(|d| d.title.text == "Child for the AI")));
    });
    assert_eq!(cx.update(|window, cx| window.focused(cx)), None);
}

// ---- Which window a bridge call acts in (`mcp_bridge::route_call`) ----

/// A call through the app's loop (`serve_calls`, on its own channel);
/// its answer.
fn through_loop(tx: &async_channel::Sender<crate::mcp_bridge::Call>, tool: &str, args: serde_json::Value, cx: &mut VisualTestContext) -> Result<Vec<serde_json::Value>, String> {
    let (reply, rx) = std::sync::mpsc::channel();
    tx.send_blocking(crate::mcp_bridge::Call::new(tool, args, reply)).unwrap();
    cx.run_until_parked();
    rx.try_recv().expect("the call was answered")
}

fn context_note(r: Result<Vec<serde_json::Value>, String>) -> u64 {
    let c: serde_json::Value = serde_json::from_str(r.unwrap()[0]["text"].as_str().unwrap()).unwrap();
    c["note"]["id"].as_u64().unwrap()
}

/// Closing the window that started the app leaves the AI's tools working:
/// a note is still made, and get_context answers from the window left.
#[gpui::test]
fn closing_the_launch_window_leaves_the_ai_s_tools_working(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-bridge-close-first");
    let _turn = crate::ai_ask::tests::turn();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let mut second = cx.clone();
    let (_a, acx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    acx.update(|_, cx| crate::mcp_bridge::serve_calls(rx, cx));
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    bcx.run_until_parked();
    assert!(through_loop(&tx, "list_notes", json!({}), bcx).is_ok(), "works with both open");
    acx.update(|window, _| window.remove_window());
    bcx.run_until_parked();
    let made = through_loop(&tx, "create_note", json!({ "title": "After the first window closed" }), bcx);
    assert!(made.is_ok(), "{made:?}");
    assert!(b.read_with(bcx, |ws, cx| crate::ai_journal::tests::all(ws.lib(cx)).iter().any(|&id| ws.lib(cx).get(id).unwrap().title.text == "After the first window closed")));
    let open_in_b = b.read_with(bcx, |ws, _| ws.current.unwrap());
    assert_eq!(context_note(through_loop(&tx, "get_context", json!({}), bcx)), open_in_b.0);
}

/// With the app in the background, a call acts in the window active
/// last, not the first one; if that one is closed, in one still open.
#[gpui::test]
fn a_call_in_the_background_acts_in_the_window_active_last(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-bridge-last-active");
    let _turn = crate::ai_ask::tests::turn();
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (tx, rx) = async_channel::unbounded();
    acx.update(|_, cx| crate::mcp_bridge::serve_calls(rx, cx));
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    bcx.run_until_parked();
    // B shows another note than A.
    let in_a = a.read_with(acx, |ws, _| ws.current.unwrap());
    let other = b.read_with(bcx, |ws, cx| crate::ai_journal::tests::all(ws.lib(cx)).into_iter().find(|&id| id != in_a).unwrap());
    b.update_in(bcx, |ws, window, cx| ws.open(other, window, cx));
    bcx.run_until_parked();
    // B active, then the app in the background.
    bcx.update(|window, _| window.activate_window());
    bcx.run_until_parked();
    bcx.deactivate_window();
    assert_eq!(bcx.update(|_, cx| cx.active_window()), None, "the app is in the background");
    assert_eq!(context_note(through_loop(&tx, "get_context", json!({}), bcx)), other.0, "B, the window active last");
    // A active last.
    acx.update(|window, _| window.activate_window());
    acx.run_until_parked();
    acx.deactivate_window();
    assert_eq!(context_note(through_loop(&tx, "get_context", json!({}), acx)), in_a.0, "now A");
    // A closed: B, the one still open.
    acx.update(|window, _| window.remove_window());
    bcx.run_until_parked();
    assert_eq!(context_note(through_loop(&tx, "get_context", json!({}), bcx)), other.0);
}

/// The AI renames the open note: the title shows it and it's saved; the
/// AI's Undo gives the old title back.
#[gpui::test]
fn the_ai_renames_the_open_note_and_its_undo_gives_the_title_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-note-rename");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, cx) = open(cx);
    let (_, child) = parent_and_child(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.open(child, window, cx));
    cx.run_until_parked();
    let r = run(&ws, "note.rename", json!({ "note": child.0.to_string(), "title": "  Renamed\n by the AI " }), cx);
    assert_eq!(text(r), "Renamed it \u{201C}Renamed by the AI\u{201D}.");
    let titles = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| (ws.editor.read(cx).core.doc.title.text.clone(), ws.lib(cx).get(child).unwrap().title.text.clone()));
    assert_eq!(titles(&ws, cx), ("Renamed by the AI".into(), "Renamed by the AI".into()));
    assert_eq!(crate::persistence::load().unwrap().get(child).unwrap().title.text, "Renamed by the AI", "saved");
    ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).expect("an action to undo");
    cx.run_until_parked();
    assert_eq!(titles(&ws, cx), ("Child for the AI".into(), "Child for the AI".into()));
    assert_eq!(crate::persistence::load().unwrap().get(child).unwrap().title.text, "Child for the AI");
}

/// The AI moves a note to the top level; saved; the AI's Undo puts it back
/// under its parent. A move under itself is refused.
#[gpui::test]
fn the_ai_moves_a_note_and_its_undo_puts_it_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-note-move");
    let _turn = crate::ai_ask::tests::turn();
    crate::ai_journal::journal().entries.clear();
    crate::persistence::write_meta(crate::ai_lock::TRUST_KEY, "edits");
    let (ws, cx) = open(cx);
    let (parent, child) = parent_and_child(&ws, cx);
    let n = |id: DocId| id.0.to_string();
    assert!(run(&ws, "note.move", json!({ "note": n(parent), "parent": n(child) }), cx).unwrap_err().contains("under itself"));
    assert_eq!(text(run(&ws, "note.move", json!({ "note": n(child), "index": 0 }), cx)), "Moved it to the top level.");
    assert_eq!(ws.read_with(cx, |ws, cx| (ws.lib(cx).parent(child), ws.lib(cx).roots()[0])), (None, child));
    assert_eq!(crate::persistence::load().unwrap().parent(child), None, "saved");
    ws.update(cx, |ws, cx| ws.undo_ai_action(cx)).expect("an action to undo");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).parent(child)), Some(parent));
    assert_eq!(crate::persistence::load().unwrap().parent(child), Some(parent), "saved back");
}

/// No key answers the AI's delete question with Delete: the card's
/// buttons take only clicks. Return, Space, letters (y, d, a Vim `dd`),
/// ⌘Return and Tab-then-Space, with the composer focused and then the
/// note: the note is still there and the question still open.
#[gpui::test]
fn no_key_presses_delete_on_the_ais_question(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ai-ask-no-key");
    let _turn = crate::ai_ask::tests::turn();
    let (ws, cx) = open(cx);
    let target = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let mut all: Vec<DocId> = lib.roots().to_vec();
        let mut i = 0;
        while i < all.len() {
            all.extend_from_slice(lib.children(all[i]));
            i += 1;
        }
        all.into_iter().find(|&id| lib.children(id).is_empty() && Some(id) != ws.current).unwrap()
    });
    let (tx, rx) = std::sync::mpsc::channel();
    let args = json!({ "id_or_slug": target.0.to_string() });
    let res = ws.update(cx, |ws, cx| ws.apply_tool_call("delete_note", &args, crate::mcp_bridge::asked_now(), cx));
    let id = crate::mcp_bridge::deliver(crate::mcp_bridge::Call::new("delete_note", args, tx), res).expect("a delete asks");
    ws.update(cx, |ws, cx| ws.question_came(cx));
    ws.update_in(cx, |ws, window, cx| {
        if !ws.agent_open {
            ws.toggle_agent(window, cx);
        }
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ai-ask-card").is_some(), "the card shows");
    let still = |ws: &Entity<Workspace>, cx: &mut VisualTestContext, keys: &str| {
        assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(target).is_some()), "{keys} deleted the note");
        assert_eq!(crate::ai_ask::question().map(|q| q.0), Some(id), "{keys} answered the question");
        assert!(rx.try_recv().is_err(), "{keys} sent an answer");
    };
    for (focus_composer, keys) in [(true, "enter"), (true, "space"), (true, "y"), (true, "d d"), (true, "cmd-enter"), (true, "tab space"), (true, "tab tab space"), (false, "enter"), (false, "space"), (false, "tab space")] {
        ws.update_in(cx, |ws, window, cx| {
            if focus_composer {
                ws.focus_agent(window, cx);
            } else {
                ws.refocus_editor(window, cx);
            }
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        still(&ws, cx, keys);
    }
    crate::ai_ask::settle(id, crate::ai_ask::Answer::Keep, |_, _| unreachable!());
    assert!(rx.recv().unwrap().is_ok());
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).get(target).is_some()));
}
