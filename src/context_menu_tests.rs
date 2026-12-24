//! Right-click menus (right-click-menus.md): each place's menu opens at
//! the pointer, and its keys work there.

use crate::app::Workspace;
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use learning_skills_core::DocId;

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, cx)
}

/// A note in the sidebar that isn't open, and where its row is.
fn a_row(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (DocId, Point<Pixels>) {
    let note = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let notes: Vec<DocId> = lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(lib.children(r).iter().copied())).collect();
        notes.into_iter().find(|&n| ws.tabs.index_of(n).is_none()).expect("a note that isn't open")
    });
    let at = cx.debug_bounds(Box::leak(format!("row-title-{}", note.0).into_boxed_str())).expect("its row is drawn").center();
    (note, at)
}

/// A note row's menu, the table's list (right-click-menus.md), in order.
const ROW_ITEMS: [&str; 13] = [
    "row-menu-new-tab",
    "row-menu-open-right",
    "row-menu-new-window",
    "row-menu-new-child",
    "row-menu-rename",
    "row-menu-duplicate",
    "row-menu-move",
    "row-menu-publish",
    "row-menu-pin",
    "row-menu-ai-lock",
    "row-menu-ai-lock-all",
    "row-menu-ai-hands-off",
    "row-menu-delete",
];

/// The items in the order they're drawn, top to bottom.
fn in_order(cx: &mut VisualTestContext, ids: &[&'static str]) -> Vec<&'static str> {
    let mut drawn: Vec<(Pixels, &'static str)> = ids.iter().filter_map(|id| cx.debug_bounds(id).map(|b| (b.top(), *id))).collect();
    drawn.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    drawn.into_iter().map(|(_, id)| id).collect()
}

fn shown(cx: &mut VisualTestContext, ids: &[&'static str]) -> Vec<&'static str> {
    ids.iter().copied().filter(|id| cx.debug_bounds(id).is_some()).collect()
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>, button: MouseButton, mods: Modifiers) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, button, mods);
    cx.simulate_mouse_up(at, button, mods);
    cx.run_until_parked();
}

/// A right-click on a note's row opens the same menu as its ⋯, at the
/// pointer, with the keys: ↓ Return opens the note in a new tab.
#[gpui::test]
fn right_clicking_a_note_row_opens_its_menu_at_the_pointer(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-row");
    let (ws, cx) = open(cx);
    let (note, at) = a_row(&ws, cx);
    let current = ws.read_with(cx, |ws, _| ws.current);
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &ROW_ITEMS), ROW_ITEMS.to_vec(), "the ⋯ menu's items, in its order");
    let first = cx.debug_bounds("row-menu-new-tab").expect("drawn");
    assert!((first.left() - at.x).abs() < gpui::px(16.) && first.top() >= at.y, "it opens at the pointer: {first:?} for {at:?}");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), current, "the press didn't open the note");
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.tabs.len(), tabs + 1, "Open in New Tab ran by the keys");
        assert!(ws.tabs.index_of(note).is_some());
        assert!(ws.row_menu.is_none(), "and the menu closed");
    });
}

/// A Control-click is a right-click (the macOS way), and doesn't open
/// the note.
#[gpui::test]
fn a_control_click_on_a_note_row_opens_its_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-row-ctrl");
    let (ws, cx) = open(cx);
    let (_, at) = a_row(&ws, cx);
    let current = ws.read_with(cx, |ws, _| ws.current);
    press(cx, at, MouseButton::Left, Modifiers::control());
    assert_eq!(shown(cx, &ROW_ITEMS), ROW_ITEMS.to_vec(), "the menu is open");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), current, "the note didn't open");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(shown(cx, &ROW_ITEMS).is_empty(), "Esc closed it");
}

/// Near the window's bottom edge, the menu stays inside the window.
#[gpui::test]
fn a_menu_near_the_edge_stays_in_the_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-row-edge");
    let (ws, cx) = open(cx);
    let (note, _) = a_row(&ws, cx);
    let size = cx.update(|window, _| window.viewport_size());
    let at = gpui::point(gpui::px(100.), size.height - gpui::px(10.));
    ws.update_in(cx, |ws, window, cx| crate::context_menu::open_row(ws, crate::sidebar::RowKey::Doc(note, crate::sidebar::Slot::Tree), at, window, cx));
    cx.run_until_parked();
    let last = cx.debug_bounds("row-menu-move").expect("drawn");
    assert!(last.bottom() <= size.height, "inside the window: {last:?} in {size:?}");
}

/// The owner's ask: a note locked from AI through its menu, by the keys.
#[gpui::test]
fn a_note_is_locked_from_ai_through_its_right_click_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-row-lock");
    let (ws, cx) = open(cx);
    let (note, at) = a_row(&ws, cx);
    let locked = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.update(cx, |ws, cx| crate::ai_lock_ui::row_lock(ws, note, cx).locked);
    assert!(!locked(&ws, cx));
    press(cx, at, MouseButton::Right, Modifiers::none());
    // "lock f": "Lock from AI on this Mac", not "Lock this and everything under it".
    cx.simulate_keystrokes("l o c k space f enter");
    cx.run_until_parked();
    assert!(locked(&ws, cx), "the note is locked from AI");
    assert!(shown(cx, &ROW_ITEMS).is_empty(), "and the menu closed");
}

/// A chat's row: right-click opens its ⋯ menu (Rename, Delete) at the
/// pointer, with the keys: ↓ Return renames it. The chat doesn't open.
#[gpui::test]
fn right_clicking_a_chat_row_opens_its_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-chat");
    let id = crate::persistence::save_chat(None, "SYNC TEST chat", &[crate::agent_panel::Line::User("hi".into())]).expect("saved");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.set_sidebar_tab(crate::sidebar::SidebarTab::Chats, cx));
    cx.run_until_parked();
    let at = cx.debug_bounds(Box::leak(format!("chat-row-{id}").into_boxed_str())).expect("the chat's row").center();
    let open_chat = ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat);
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &["chat-menu-rename", "chat-menu-copy", "chat-menu-delete"]), vec!["chat-menu-rename", "chat-menu-copy", "chat-menu-delete"]);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.chat.read(cx).current_chat), open_chat, "the chat didn't open");
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.chat_renaming), Some(id), "Rename ran by the keys");
}

/// A study session's row, by a Control-click: its menu, and Esc closes it.
#[gpui::test]
fn a_control_click_on_a_study_session_opens_its_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-session");
    let now = crate::persistence::now();
    let id = crate::persistence::start_session("SYNC TEST session", now - 600).expect("started");
    crate::persistence::end_session(id, now).expect("ended");
    let (ws, cx) = open(cx);
    ws.update(cx, |ws, cx| ws.set_sidebar_tab(crate::sidebar::SidebarTab::Study, cx));
    cx.run_until_parked();
    let at = cx.debug_bounds(Box::leak(format!("study-session-{id}").into_boxed_str())).expect("the session's row").center();
    let folded = ws.read_with(cx, |ws, _| ws.expanded_session);
    press(cx, at, MouseButton::Left, Modifiers::control());
    let items = ["session-menu-rename", "session-menu-delete"];
    assert_eq!(in_order(cx, &items), items.to_vec(), "its menu");
    assert_eq!(ws.read_with(cx, |ws, _| ws.expanded_session), folded, "the row didn't fold or open");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(shown(cx, &items).is_empty(), "Esc closed it");
}

/// Rename edits the name in place everywhere (a note, a chat, a session,
/// a recording), so none of them has an ellipsis.
#[test]
fn rename_in_place_has_no_ellipsis() {
    for (name, src) in [("sidebar.rs", include_str!("sidebar.rs")), ("study.rs", include_str!("study.rs")), ("editor/clip_menu.rs", include_str!("editor/clip_menu.rs"))] {
        assert!(!src.contains("\"Rename\\u{2026}\"") && !src.contains("\"Rename\u{2026}\""), "{name}: Rename with an ellipsis");
        assert!(src.contains("-rename\", \"Rename\")"), "{name}: its Rename row");
    }
}

/// Menu items are in Title Case, as macOS's are (ui-researcher-website's
/// list, 2026-12-20): none of the old sentence-case labels are back.
#[test]
fn menu_labels_are_in_title_case() {
    let files = [
        ("sidebar.rs", include_str!("sidebar.rs"), &["\"New child\"", "\"Get help\""][..]),
        ("packs_ui.rs", include_str!("packs_ui.rs"), &["\"Sign out\"", "\"account-menu-sign-in\", \"Sign in"][..]),
        ("packs_mine.rs", include_str!("packs_mine.rs"), &["\"My packs\\u{2026}\"", "\"my-packs-sign-in\".into(), \"Sign in", ".child(\"My packs\"))"][..]),
        ("app.rs", include_str!("app.rs"), &["\"opt-spelling\", \"Check spelling\"", "\"opt-full-width\", \"Full width\""][..]),
        ("editor/spell.rs", include_str!("editor/spell.rs"), &["\"spell-learn\", \"Learn spelling\"", "\"ctx-copy-block-link\", \"Copy link to block\"", "\"Header row", "\"Distribute columns", "\"Copy table as", "\"ctx-table-delete\", \"Delete table\""][..]),
        (
            "editor/table.rs",
            include_str!("editor/table.rs"),
            &["\"Insert row", "\"Insert column", "\"rows\" } else { \"row\"", "\"columns\" } else { \"column\"", "{s} up\"", "{s} left\"", "\"Align left\"", "\"Delete table\""][..],
        ),
        ("ai_lock_ui.rs", include_str!("ai_lock_ui.rs"), &["{ \"Lock from AI on this Mac\" }", "else { \"Lock this and", "\"Let AI edit\" }"][..]),
        ("editor/format_bar.rs", include_str!("editor/format_bar.rs"), &["\"To-do\", Key"][..]),
        ("editor/slash.rs", include_str!("editor/slash.rs"), &["label: \"To-do\""][..]),
        ("packs_publish.rs", include_str!("packs_publish.rs"), &["\"publish-sign-in\".into(), \"Sign in"][..]),
        ("agent_panel.rs", include_str!("agent_panel.rs"), &[".child(\"Copy details\")"][..]),
        ("editor/mod.rs", include_str!("editor/mod.rs"), &[".child(\"Copy details\")"][..]),
        ("library_error.rs", include_str!("library_error.rs"), &["else { \"Copy details\" }"][..]),
    ];
    for (file, src, old) in files {
        for o in old {
            assert!(!src.contains(o), "{file} still has {o}");
        }
    }
}

/// A tab's menu (right-click-menus.md), in order.
const TAB_ITEMS: [&str; 9] = [
    "tab-menu-close",
    "tab-menu-close-others",
    "tab-menu-close-right",
    "tab-menu-reopen",
    "tab-menu-open-right",
    "tab-menu-new-window",
    "tab-menu-reveal",
    "tab-menu-quiz",
    "row-menu-ai-lock",
];

/// Right-clicking a tab offers Close Other Tabs, and it works: only that
/// tab is left, and it's the one shown.
#[gpui::test]
fn right_clicking_a_tab_offers_close_other_tabs(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-tab");
    let (ws, cx) = open(cx);
    let notes: Vec<DocId> = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        lib.roots().iter().flat_map(|&r| std::iter::once(r).chain(lib.children(r).iter().copied())).filter(|&n| ws.tabs.index_of(n).is_none()).collect()
    });
    assert!(notes.len() >= 3, "the welcome notes");
    ws.update_in(cx, |ws, window, cx| {
        ws.open_in_new_tab(notes[0], false, window, cx);
        ws.open_in_new_tab(notes[1], false, window, cx);
    });
    cx.run_until_parked();
    let n = ws.read_with(cx, |ws, _| ws.tabs.len());
    assert!(n >= 3);
    let keep = ws.read_with(cx, |ws, _| ws.tabs.tabs()[1].id);
    let at = cx.debug_bounds("tab-1").expect("the second tab is drawn").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &TAB_ITEMS), TAB_ITEMS.to_vec(), "the tab's items, in order");
    let item = cx.debug_bounds("tab-menu-close-others").unwrap().center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.tabs.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![keep], "only that tab is left");
        assert_eq!(ws.current, Some(keep), "and it's shown");
        assert!(ws.row_menu.is_none(), "the menu closed");
    });
    // Reopen Closed Tab is there now, and brings one back.
    let at = cx.debug_bounds("tab-0").expect("the tab is drawn").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    let item = cx.debug_bounds("tab-menu-reopen").unwrap().center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.len()), 2);
}

/// The sidebar's empty space, below the notes (right-click-menus.md):
/// New Note, Collapse All, Expand All, each doing what it says.
#[gpui::test]
fn right_clicking_empty_sidebar_space_offers_new_note_and_folding(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-space");
    let (ws, cx) = open(cx);
    let space = cx.debug_bounds("notes-tab").expect("the notes are drawn");
    let at = gpui::point(space.center().x, space.bottom() - gpui::px(12.));
    let parents: Vec<DocId> = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        lib.roots().iter().copied().filter(|&r| !lib.children(r).is_empty()).collect()
    });
    assert!(!parents.is_empty(), "a welcome note with notes under it");
    const ITEMS: [&str; 3] = ["space-menu-new", "space-menu-collapse", "space-menu-expand"];
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &ITEMS), ITEMS.to_vec(), "its items, in order");
    let item = cx.debug_bounds("space-menu-collapse").expect("space-menu-collapse is drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    ws.read_with(cx, |ws, cx| {
        assert!(parents.iter().all(|p| ws.sh(cx).collapsed.contains(p)), "Collapse All folds every note with notes under it");
        assert!(ws.row_menu.is_none(), "and the menu closed");
    });
    press(cx, at, MouseButton::Right, Modifiers::none());
    let item = cx.debug_bounds("space-menu-expand").expect("space-menu-expand is drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    ws.read_with(cx, |ws, cx| assert!(ws.sh(cx).collapsed.is_empty(), "Expand All unfolds them all"));
    let notes = ws.read_with(cx, |ws, cx| ws.lib(cx).len());
    press(cx, at, MouseButton::Right, Modifiers::none());
    let item = cx.debug_bounds("space-menu-new").expect("space-menu-new is drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    assert_eq!(ws.read_with(cx, |ws, cx| ws.lib(cx).len()), notes + 1, "New Note made one");
}

/// A crumb in the view header (right-click-menus.md): Open, Open in New
/// Tab, Reveal in Sidebar; on the open note's own crumb, no Open.
#[gpui::test]
fn right_clicking_a_crumb_offers_open_and_reveal(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-crumb");
    let (ws, cx) = open(cx);
    let (parent, child) = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let p = lib.roots().iter().copied().find(|&r| !lib.children(r).is_empty()).expect("a welcome note with notes under it");
        (p, lib.children(p)[0])
    });
    ws.update_in(cx, |ws, window, cx| ws.open(child, window, cx));
    cx.run_until_parked();
    const ITEMS: [&str; 3] = ["crumb-menu-open", "crumb-menu-new-tab", "crumb-menu-reveal"];
    let at = cx.debug_bounds(Box::leak(format!("crumb-{}", parent.0).into_boxed_str())).expect("the parent's crumb is drawn").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &ITEMS), ITEMS.to_vec(), "its items, in order");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(child), "the press didn't open it");
    let tabs = ws.read_with(cx, |ws, _| ws.tabs.len());
    let item = cx.debug_bounds("crumb-menu-new-tab").expect("drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.tabs.len(), tabs + 1, "Open in New Tab");
        assert!(ws.tabs.index_of(parent).is_some());
        assert!(ws.row_menu.is_none(), "and the menu closed");
    });
    // The open note's own crumb: already open, so no Open.
    let now = ws.read_with(cx, |ws, _| ws.current).expect("a note is open");
    let at = cx.debug_bounds(Box::leak(format!("crumb-{}", now.0).into_boxed_str())).expect("its own crumb").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &ITEMS), vec!["crumb-menu-new-tab", "crumb-menu-reveal"]);
}

/// Hovering a tab shows no tooltip (the owner, 2026-12-21); its Close
/// button still says what it does.
#[gpui::test]
fn a_tab_has_no_tooltip_but_its_close_button_does(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("tab-tooltip");
    let (ws, cx) = open(cx);
    // Two tabs: the only one has no Close button. The active one is asked,
    // whose button always shows.
    let other = a_row(&ws, cx).0;
    ws.update_in(cx, |ws, window, cx| {
        ws.open_in_new_tab(other, true, window, cx);
        window.activate_window();
    });
    cx.run_until_parked();
    let hover = |cx: &mut VisualTestContext, at: Point<Pixels>| {
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        cx.debug_bounds("tooltip").is_some()
    };
    let i = ws.read_with(cx, |ws, _| ws.tabs.active());
    let named = |what: &str| -> &'static str { Box::leak(format!("{what}-{i}").into_boxed_str()) };
    let tab = cx.debug_bounds(named("tab")).expect("the tab is drawn");
    assert!(!hover(cx, tab.center()), "no tooltip on the tab");
    let close = cx.debug_bounds(named("tab-close")).expect("its Close button").center();
    assert!(hover(cx, close), "Close Tab's tooltip stays");
}

/// The right panel's rows ("Notes under this one") have the note row's
/// menu, plus Reveal in Sidebar: where the note is in the whole tree. The
/// sidebar's own rows don't need it.
#[gpui::test]
fn the_right_panel_s_rows_can_reveal_in_the_sidebar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-subtree");
    let (ws, cx) = open(cx);
    let (parent, child) = ws.read_with(cx, |ws, cx| {
        let lib = ws.lib(cx);
        let p = lib.roots().iter().copied().find(|&r| !lib.children(r).is_empty()).expect("a welcome note with notes under it");
        (p, lib.children(p)[0])
    });
    // The sidebar's row: no Reveal.
    let at = cx.debug_bounds(Box::leak(format!("row-title-{}", child.0).into_boxed_str())).expect("the sidebar's row").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert!(cx.debug_bounds("row-menu-new-tab").is_some() && cx.debug_bounds("row-menu-reveal").is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    // The right panel open on the parent, the sidebar shut: its row.
    ws.update_in(cx, |ws, window, cx| {
        ws.open(parent, window, cx);
        ws.sidebar_open = false;
        ws.subtree_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    let at = cx.debug_bounds(Box::leak(format!("row-title-{}", child.0).into_boxed_str())).expect("the right panel's row").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    let mut items: Vec<&str> = ROW_ITEMS.to_vec();
    items.insert(3, "row-menu-reveal");
    assert_eq!(in_order(cx, &items), shown(cx, &items), "drawn in order");
    assert!(shown(cx, &items).starts_with(&["row-menu-new-tab", "row-menu-open-right", "row-menu-new-window", "row-menu-reveal"]));
    let item = cx.debug_bounds("row-menu-reveal").expect("drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    ws.read_with(cx, |ws, _| {
        assert!(ws.sidebar_open && ws.sidebar_highlight == Some(child), "shown in the sidebar");
        assert!(ws.row_menu.is_none(), "and the menu closed");
    });
}

/// A note that links here, under the open note: Open (at the block that
/// links, as a click), Open in New Tab, Reveal in Sidebar; a Control-click
/// opens it too, and opens no note.
#[gpui::test]
fn right_clicking_a_backlink_offers_open_and_reveal(cx: &mut TestAppContext) {
    use learning_skills_core::{Block, BlockId, BlockKind, RichText};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-backlink");
    let (ws, cx) = open(cx);
    let (target, linker) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let target = s.library.create_note("SYNC TEST target", None).unwrap();
            let linker = s.library.create_note("SYNC TEST linker", None).unwrap();
            let mut b = Block::new(BlockId(9001), BlockKind::Text);
            b.text = RichText::plain("See [[SYNC TEST target]].");
            let mut first = Block::new(BlockId(9000), BlockKind::Text);
            first.text = RichText::plain("Above it.");
            // Not the last block: a note opens with the caret on its last.
            let mut after = Block::new(BlockId(9002), BlockKind::Text);
            after.text = RichText::plain("Below it.");
            s.library.get_mut(linker).unwrap().blocks = vec![first, b, after];
            s.library.mark_dirty(linker);
            crate::persistence::save_changes(&mut s.library);
            (target, linker)
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open(target, window, cx));
    cx.run_until_parked();
    const ITEMS: [&str; 3] = ["backlink-menu-open", "backlink-menu-new-tab", "backlink-menu-reveal"];
    let at = cx.debug_bounds("backlink-0").expect("the backlink is drawn").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(in_order(cx, &ITEMS), ITEMS.to_vec(), "its items, in order");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(target), "the press didn't open it");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.row_menu.is_none()), "Esc closes it");
    // A Control-click: the menu, and still no note opened.
    let at = cx.debug_bounds("backlink-0").expect("drawn").center();
    press(cx, at, MouseButton::Left, Modifiers::control());
    assert_eq!(shown(cx, &ITEMS), ITEMS.to_vec());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(target));
    // Open: the linking note, at the block that links.
    let item = cx.debug_bounds("backlink-menu-open").expect("drawn").center();
    press(cx, item, MouseButton::Left, Modifiers::none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(linker));
    assert!(ws.read_with(cx, |ws, _| ws.row_menu.is_none()), "and the menu closed");
    let caret = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret.block));
    assert_eq!(caret, Some(BlockId(9001)), "at the block that links");
}

/// The hint the menu row `id` is drawn with.
fn hint(cx: &mut VisualTestContext, id: &'static str) -> Option<String> {
    assert!(cx.debug_bounds(id).is_some(), "{id} is drawn");
    crate::design::menu::hint_shown(id).unwrap_or_else(|| panic!("{id} was drawn"))
}

fn key_of(cx: &mut VisualTestContext, action: &dyn gpui::Action) -> Option<String> {
    cx.update(|_, cx| crate::shortcuts::key_of(action, cx)).map(|k| k.to_string())
}

/// The tab's menu shows the keys bound to Close Tab and Reopen Closed
/// Tab, whichever they are: bind another and the row follows.
#[gpui::test]
fn the_tab_menu_shows_the_keys_that_are_bound(cx: &mut TestAppContext) {
    use crate::shortcuts_tests::drawn;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-tab-keys");
    let (ws, cx) = open(cx);
    let other = a_row(&ws, cx).0;
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(other, false, window, cx));
    cx.run_until_parked();
    let at = cx.debug_bounds("tab-1").expect("the second tab is drawn").center();
    press(cx, at, MouseButton::Right, Modifiers::none());
    let (close, reopen) = (key_of(cx, &crate::app::CloseTab), key_of(cx, &crate::app::ReopenClosedTab));
    assert!(close.is_some() && reopen.is_some(), "both have a key");
    assert_eq!((hint(cx, "tab-menu-close"), hint(cx, "tab-menu-reopen")), (close, reopen));
    ws.update(cx, |ws, cx| {
        ws.row_menu = None;
        cx.notify();
    });
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([gpui::KeyBinding::new("ctrl-alt-w", crate::app::CloseTab, Some("Workspace"))]);
    });
    cx.run_until_parked();
    press(cx, at, MouseButton::Right, Modifiers::none());
    assert_eq!(hint(cx, "tab-menu-close"), drawn("ctrl-alt-w"), "the key bound now");
    assert_eq!(hint(cx, "tab-menu-reopen"), None, "no key bound: no hint");
}

/// The sidebar's keys are read too: the gear's tooltip, Settings… in the
/// account menu, New Note in the empty space's menu, the search field's
/// label.
#[gpui::test]
fn the_sidebar_shows_the_keys_that_are_bound(cx: &mut TestAppContext) {
    use crate::shortcuts_tests::{drawn, tip_of};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("ctx-sidebar-keys");
    let (ws, cx) = open(cx);
    cx.update(|window, _| window.activate_window());
    let settings = key_of(cx, &crate::settings_overlay::OpenSettings);
    assert!(settings.is_some(), "Settings has a key");
    assert_eq!(tip_of(cx, "sidebar-settings"), ("Settings".to_string(), settings));
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([
            gpui::KeyBinding::new("ctrl-alt-s", crate::settings_overlay::OpenSettings, None),
            gpui::KeyBinding::new("ctrl-alt-n", crate::app::NewDoc, Some("Workspace")),
            gpui::KeyBinding::new("ctrl-alt-k", crate::app::OpenSearch, Some("Workspace")),
        ]);
    });
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(tip_of(cx, "sidebar-settings"), ("Settings".to_string(), drawn("ctrl-alt-s")));
    assert!(cx.debug_bounds("sidebar-search-key").is_some(), "the search field's key is drawn");
    let space = cx.debug_bounds("notes-tab").expect("the notes are drawn");
    press(cx, gpui::point(space.center().x, space.bottom() - gpui::px(12.)), MouseButton::Right, Modifiers::none());
    assert_eq!(hint(cx, "space-menu-new"), drawn("ctrl-alt-n"));
    ws.update(cx, |ws, cx| {
        ws.row_menu = None;
        cx.notify();
    });
    cx.run_until_parked();
    let chip = cx.debug_bounds("account-chip").expect("the account chip").center();
    press(cx, chip, MouseButton::Left, Modifiers::none());
    assert_eq!(hint(cx, "account-menu-settings"), drawn("ctrl-alt-s"));
    // With no key bound, the search field shows none.
    cx.update(|_, cx| cx.clear_key_bindings());
    ws.update(cx, |ws, cx| {
        ws.row_menu = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("sidebar-search-key").is_none(), "no key, no label");
}
