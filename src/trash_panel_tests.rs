//! Deleted Notes in the ⋯ menu, File and the commands, as a panel over
//! the editor (`deleted-notes-in-more.md`); the sidebar row is gone.
//! Made-up notes only, in the test folder.

use super::Workspace;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1100.), px(800.)));
    cx.run_until_parked();
    (ws, cx)
}

/// "SYNC TEST keep" (open) and "SYNC TEST gone" and "SYNC TEST also",
/// both deleted, "also" last. The starter notes left out.
fn deleted_two(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, DocId, DocId) {
    let made = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, cx| {
            let old = sh.library.roots().to_vec();
            let mut ids = Vec::new();
            for t in ["SYNC TEST keep", "SYNC TEST gone", "SYNC TEST also"] {
                let id = sh.library.create_note(t, None).unwrap();
                let mut b = Block::new(BlockId(500), BlockKind::Text);
                b.text = RichText::plain("Words");
                sh.library.get_mut(id).unwrap().blocks = vec![b];
                ids.push(id);
            }
            old.into_iter().for_each(|id| sh.library.remove(id));
            crate::persistence::save_changes(&mut sh.library);
            cx.notify();
            (ids[0], ids[1], ids[2])
        })
    });
    cx.run_until_parked();
    crate::trash_ui::empty_all_for_tests();
    let (keep, gone, also) = made;
    for id in [gone, also] {
        ws.update_in(cx, |ws, window, cx| ws.delete_doc(id, window, cx));
        cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ws.update_in(cx, |ws, window, cx| ws.open(keep, window, cx));
    cx.run_until_parked();
    made
}

fn click(cx: &mut VisualTestContext, what: &str) {
    let b = cx.debug_bounds(Box::leak(what.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{what} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn panel_open(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    let open = ws.read_with(cx, |ws, _| ws.trash_rows.is_some());
    open && cx.debug_bounds("trash-panel").is_some()
}

fn titles(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, _| ws.trash_rows.as_ref().map(|r| r.iter().map(|t| t.title.clone()).collect()).unwrap_or_default())
}

fn title_of_current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    ws.read_with(cx, |ws, cx| ws.current.and_then(|id| ws.lib(cx).get(id)).map(|d| d.title.text.clone()))
}

/// The File menu's item names.
fn file_menu(trash: bool) -> Vec<String> {
    let menus = crate::menus(crate::Shown { trash, ..Default::default() });
    let file = menus.into_iter().find(|m| m.name.as_ref() == "File").expect("a File menu");
    file.items
        .into_iter()
        .filter_map(|i| match i {
            gpui::MenuItem::Action { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

/// 1. ⋯ › Deleted Notes…, above Delete: the list over the editor, the
/// note just deleted in it. Restore brings it back, opens it, and the
/// panel closes.
#[gpui::test]
fn the_more_menu_opens_deleted_notes_and_restore_opens_the_note(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-more");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    click(cx, "ed-opts");
    let (item, delete) = (cx.debug_bounds("opt-deleted-notes").expect("in the menu"), cx.debug_bounds("opt-delete").expect("Delete"));
    assert!(item.origin.y < delete.origin.y, "above Delete");
    click(cx, "opt-deleted-notes");
    assert!(panel_open(&ws, cx), "the panel over the editor");
    assert!(cx.debug_bounds("opt-delete").is_none(), "the menu closed");
    assert_eq!(titles(&ws, cx), ["SYNC TEST also", "SYNC TEST gone"], "the latest first");
    click(cx, "trash-restore-1");
    assert_eq!(title_of_current(&ws, cx).as_deref(), Some("SYNC TEST gone"), "restored and opened");
    assert!(!panel_open(&ws, cx), "and the panel closed");
}

/// 2. File › Deleted Notes… and the command open the same list.
#[gpui::test]
fn file_and_the_command_open_the_same_list(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-file");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    assert!(file_menu(true).iter().any(|n| n == "Deleted Notes\u{2026}"), "{:?}", file_menu(true));
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    assert!(panel_open(&ws, cx), "the File item's action");
    assert_eq!(titles(&ws, cx).len(), 2);
    cx.simulate_keystrokes("escape");
    assert!(!panel_open(&ws, cx));
    let r = ws.update_in(cx, |ws, window, cx| ws.run_command("trash.open", &serde_json::json!({}), crate::app::commands::By::User, window, cx));
    cx.run_until_parked();
    assert!(r.is_ok(), "{r:?}");
    assert!(panel_open(&ws, cx), "the command");
    assert!(!crate::app::commands::COMMANDS.iter().any(|c| c.id == "trash.open" && c.ai), "not one the AI can run");
}

/// 3. The sidebar has no Deleted Notes row.
#[gpui::test]
fn the_sidebar_has_no_deleted_notes_row(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-sidebar");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    assert!(ws.read_with(cx, |ws, _| ws.sidebar_open), "the sidebar shows");
    assert!(cx.debug_bounds("deleted-notes").is_none(), "no row at its foot");
}

/// 4. Switched off: none of the three ways in is there.
#[gpui::test]
fn switched_off_there_is_no_way_in(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-off");
    crate::persistence::write_meta(crate::trash_ui::SWITCH, "0");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    click(cx, "ed-opts");
    assert!(cx.debug_bounds("opt-delete").is_some() && cx.debug_bounds("opt-deleted-notes").is_none(), "not in the menu");
    assert!(!file_menu(false).iter().any(|n| n.starts_with("Deleted Notes")), "not in File");
    let r = ws.update_in(cx, |ws, window, cx| ws.run_command("trash.open", &serde_json::json!({}), crate::app::commands::By::User, window, cx));
    cx.run_until_parked();
    assert!(r.is_err() && !panel_open(&ws, cx), "the command does nothing: {r:?}");
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    assert!(!panel_open(&ws, cx), "nor the action");
}

/// 5. Keys: ↓ then Return restores the second row; Escape closes with
/// nothing restored, and the keys go back to the note.
#[gpui::test]
fn down_and_return_restore_and_escape_closes(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-keys");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert!(!panel_open(&ws, cx), "Escape closes");
    assert_eq!(titles(&ws, cx), Vec::<String>::new());
    assert_eq!(crate::trash_ui::rows().len(), 2, "nothing restored");
    let note_keys = cx.update(|window, cx| {
        use gpui::Focusable;
        ws.read(cx).editor.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(note_keys, "the keys back in the note");
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    let body = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.len());
    let before = body(&ws, cx);
    cx.simulate_keystrokes("down enter");
    assert_eq!(title_of_current(&ws, cx).as_deref(), Some("SYNC TEST gone"), "the second row, restored and opened");
    assert!(!panel_open(&ws, cx));
    ws.update_in(cx, |ws, window, cx| {
        let keep = ws.lib(cx).roots().iter().copied().find(|&r| ws.lib(cx).get(r).is_some_and(|d| d.title.text == "SYNC TEST keep")).unwrap();
        ws.open(keep, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(body(&ws, cx), before, "Return never reached the note behind");
}

/// Empty's question: Cancel (or its Escape) leaves the panel open; Empty
/// empties it and it stays, saying so. A click outside closes it.
#[gpui::test]
fn the_empty_question_and_a_click_outside(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-empty");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    click(cx, "trash-empty");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(panel_open(&ws, cx), "Cancel keeps the panel");
    assert_eq!(titles(&ws, cx).len(), 2);
    click(cx, "trash-empty");
    cx.simulate_prompt_answer("Empty");
    cx.run_until_parked();
    assert!(panel_open(&ws, cx) && titles(&ws, cx).is_empty(), "emptied, still open");
    assert!(cx.debug_bounds("trash-none").is_some(), "\u{201c}No deleted notes.\u{201d}");
    // The caret at the note's start, then a click outside the card, in
    // the note below it: had the click reached the note, the caret would
    // move.
    let first = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].id);
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.set_sel(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: first, offset: 0 }))));
    cx.run_until_parked();
    let card = cx.debug_bounds("trash-panel").unwrap();
    let word = ws.read_with(cx, |ws, cx| ws.editor.read(cx).text_cache.borrow().get(&first).expect("laid out").rects_for(0..1)[0].center());
    let outside = gpui::point(word.x, card.origin.y + card.size.height + px(30.));
    let caret = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel);
    let before = caret(&ws, cx);
    cx.simulate_mouse_move(outside, None, Modifiers::none());
    cx.simulate_click(outside, Modifiers::none());
    cx.run_until_parked();
    assert!(!panel_open(&ws, cx), "a click outside closes it");
    assert_eq!(caret(&ws, cx), before, "and the click went no further: the note behind is as it was");
}

/// ⌘Z with the panel open is the panel's, not the note's: nothing in the
/// note behind is undone.
#[gpui::test]
fn undo_keys_dont_reach_the_note_behind(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-undo-keys");
    let (ws, cx) = open(cx);
    deleted_two(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.simulate_keystrokes("end x y");
    let text = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone());
    let typed = text(&ws, cx);
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-z cmd-z");
    assert!(panel_open(&ws, cx));
    assert_eq!(text(&ws, cx), typed, "nothing undone behind the panel");
}

/// Delete or Backspace on a row does nothing: there's no per-row delete,
/// and the note behind isn't deleted.
#[gpui::test]
fn delete_keys_on_the_panel_do_nothing(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-delete-keys");
    let (ws, cx) = open(cx);
    let (keep, _, _) = deleted_two(&ws, cx);
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    cx.simulate_keystrokes("backspace delete cmd-backspace");
    assert!(panel_open(&ws, cx), "still open");
    assert_eq!(crate::trash_ui::rows().len(), 2, "both still listed");
    assert!(ws.read_with(cx, |ws, cx| ws.lib(cx).contains(keep)), "the note behind is still there");
}

/// A note deleted while "Empty Deleted Notes?" is open (here by a save,
/// as a pulled delete is): answering Empty hides nothing, the list is
/// drawn again with all three, and the panel says why
/// (empty-hides-only-shown.md, test 1).
#[gpui::test]
fn a_delete_while_asking_empties_nothing_and_says_so(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("trash-panel-empty-changed");
    let (ws, cx) = open(cx);
    let (keep, _, _) = deleted_two(&ws, cx);
    cx.dispatch_action(crate::trash_panel::OpenDeletedNotes);
    cx.run_until_parked();
    assert_eq!(titles(&ws, cx).len(), 2);
    click(cx, "trash-empty");
    std::thread::sleep(std::time::Duration::from_millis(5));
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            sh.library.remove(keep);
            crate::persistence::save_changes(&mut sh.library);
        })
    });
    cx.simulate_prompt_answer("Empty");
    cx.run_until_parked();
    let mut got = titles(&ws, cx);
    got.sort();
    assert_eq!(got, ["SYNC TEST also", "SYNC TEST gone", "SYNC TEST keep"], "nothing hidden, the list drawn again");
    let note = ws.read_with(cx, |ws, _| ws.trash_panel.note.clone());
    assert_eq!(note.as_deref(), Some("Deleted Notes changed while you were asking. Nothing was emptied. Look again."));
    assert!(cx.debug_bounds("trash-note").is_some(), "said on the panel's line");
    let mut stored: Vec<String> = crate::trash_ui::rows().into_iter().map(|r| r.title).collect();
    stored.sort();
    assert_eq!(stored, got, "and nothing hidden in the store");
}
