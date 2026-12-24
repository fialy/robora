//! Keys in a menu (`Popover`): ↑↓ light a row, Return picks it, typing
//! jumps to a row by its first letters. Through the sidebar's row menu.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// The row menu of the first note, open and with the keys.
fn row_menu(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    // A note that isn't open, so Open in New Tab adds a tab.
    let note = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let notes: Vec<DocId> = lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(lib.children(r).iter().copied())).collect();
        notes.into_iter().find(|&n| ws.tabs.index_of(n).is_none()).expect("a note that isn't open")
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.sidebar_open = true;
        ws.row_menu = Some(crate::sidebar::RowMenu {
            row: crate::sidebar::RowKey::Doc(note, crate::sidebar::Slot::Tree),
            pos: gpui::point(gpui::px(120.), gpui::px(120.)),
            corner: gpui::Anchor::TopLeft,
        });
        window.focus(&ws.row_menu_focus, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("row-menu-new-tab").is_some(), "the menu is open");
    note
}

#[gpui::test]
fn down_then_return_picks_the_first_row(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-down");
    let (ws, cx) = open(cx);
    let note = row_menu(&ws, cx);
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert!(ws.row_menu.is_none(), "picking closes the menu");
        assert_eq!(ws.tabs.len(), tabs + 1, "Open in New Tab ran");
        assert!(ws.tabs.index_of(note).is_some());
    });
}

#[gpui::test]
fn arrows_move_and_wrap(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-wrap");
    let (ws, cx) = open(cx);
    let note = row_menu(&ws, cx);
    // Up from nothing: the last row; down from it: round to the first.
    cx.simulate_keystrokes("up down enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert!(ws.tabs.index_of(note).is_some() && ws.tabs.len() == 2, "the first row ran"));
}

#[gpui::test]
fn typing_jumps_to_a_row_by_its_first_letters(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-type");
    let (ws, cx) = open(cx);
    let note = row_menu(&ws, cx);
    let before = ws.read_with(cx, |ws, cx| ws.lib(cx).children(note).len());
    // "n": New child, the one row starting with n.
    cx.simulate_keystrokes("n enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| assert_eq!(ws.lib(cx).children(note).len(), before + 1, "a child was made"));
}

#[gpui::test]
fn return_with_no_row_lit_does_nothing_and_escape_closes(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-escape");
    let (ws, cx) = open(cx);
    row_menu(&ws, cx);
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert!(ws.row_menu.is_some() && ws.tabs.len() == tabs, "nothing picked"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert!(ws.row_menu.is_none(), "Esc closes it"));
}

/// One lit row: the pointer on a row makes it the lit one, and ↓ goes on
/// from there.
#[gpui::test]
fn the_pointer_lights_a_row_and_down_goes_on_from_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-pointer");
    let (ws, cx) = open(cx);
    let note = row_menu(&ws, cx);
    let before = ws.read_with(cx, |ws, cx| ws.lib(cx).children(note).len());
    // ↓ lights the first row; then the pointer on the one above New child.
    cx.simulate_keystrokes("down");
    let at = cx.debug_bounds("row-menu-new-window").expect("Open in New Window").center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    // ↓ from the pointer's row is New child, not the second row.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| assert_eq!(ws.lib(cx).children(note).len(), before + 1, "New child ran"));
}

// ---- every menu takes the keys as it opens, and gives them back ----

fn options_menu(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        let f = ws.editor.read(cx).focus.clone();
        window.focus(&f, cx);
        ws.options_menu = Some(gpui::point(gpui::px(400.), gpui::px(60.)));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("opt-full-width").is_some(), "the ⋯ menu is open");
}

fn editor_has_keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ws.read(cx).editor.read(cx).focus.is_focused(window))
}

/// The view's ⋯ menu, which keeps no focus handle of its own: typing and
/// Return pick a row, and the keys go back to the note after.
#[gpui::test]
fn the_view_menu_answers_the_keys_and_gives_them_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-view");
    let (ws, cx) = open(cx);
    let wide = ws.read_with(cx, |ws, cx| ws.editor.read(cx).full_width);
    options_menu(&ws, cx);
    cx.simulate_keystrokes("f u enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert_ne!(ws.editor.read(cx).full_width, wide, "Full width ran");
        assert!(ws.options_menu.is_none(), "and the menu closed");
    });
    assert!(editor_has_keys(&ws, cx), "the note has the keys again");
}

/// Esc closes it, and the keys go back to the note.
#[gpui::test]
fn escape_closes_the_view_menu_and_the_note_has_the_keys(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-view-esc");
    let (ws, cx) = open(cx);
    options_menu(&ws, cx);
    assert!(!editor_has_keys(&ws, cx), "the open menu has the keys");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.options_menu.is_none()), "Esc closed it");
    assert!(editor_has_keys(&ws, cx), "the note has the keys again");
}

/// The editor's right-click menu, drawn inside the editor: its arrows and
/// Return are the menu's, not the note's.
#[gpui::test]
fn the_editors_menu_takes_the_arrows_and_return_from_the_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-editor");
    let (ws, cx) = open(cx);
    let editor = ws.read_with(cx, |ws, _| ws.editor.clone());
    let at = gpui::point(gpui::px(500.), gpui::px(220.));
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ctx-paste").is_some(), "the right-click menu is open");
    let text = |cx: &mut VisualTestContext| editor.read_with(cx, |ed, _| format!("{:?}", ed.core.doc));
    let before = text(cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("PASTED".into()));
    // ↓ ↑ are the menu's (the caret doesn't move); "pa" lights Paste.
    cx.simulate_keystrokes("down up p a enter");
    cx.run_until_parked();
    let after = text(cx);
    assert_eq!(after.matches("PASTED").count(), 1, "Paste ran, once");
    assert_eq!(before.replace("PASTED", ""), before, "it wasn't there before");
    assert!(cx.debug_bounds("ctx-paste").is_none(), "the menu closed");
    assert!(editor_has_keys(&ws, cx), "the note has the keys again");
}

/// Letters typed within a second make one prefix; after a second's pause a
/// letter starts again, from past the lit row. By the app's clock (the
/// fake one in tests), so a loaded machine can't split or join them.
#[gpui::test]
fn a_pause_of_a_second_starts_the_typing_again(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("menu-keys-pause");
    let (ws, cx) = open(cx);
    row_menu(&ws, cx);
    let lit = |cx: &mut VisualTestContext, id: &str| cx.debug_bounds(Box::leak(format!("{id}-lit").into_boxed_str())).is_some();
    cx.simulate_keystrokes("o");
    assert!(lit(cx, "row-menu-new-tab"), "o: Open in New Tab");
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    cx.simulate_keystrokes("o");
    assert!(lit(cx, "row-menu-open-right"), "o after a pause: the next row with o");
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.simulate_keystrokes("o");
    assert!(lit(cx, "row-menu-open-right"), "o again at once: \"oo\", no row, the lit one stays");
    cx.executor().advance_clock(std::time::Duration::from_millis(1500));
    cx.simulate_keystrokes("o");
    assert!(lit(cx, "row-menu-new-window"), "and after a pause, on to the third");
}
