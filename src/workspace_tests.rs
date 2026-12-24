//! A whole `Workspace` in a test window, on a temporary library
//! (`persistence::TestDir`): never the real one.

use super::{NewDoc, Workspace};
use gpui::{AppContext as _, Entity, Focusable, TestAppContext, VisualTestContext};

/// A fresh library (the welcome notes) in a test window. The update
/// check is marked done today, so nothing goes to the network.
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

/// File › New Note and ⌘N: the new note's title has the caret, so what
/// you type first is its title (41a2268), on a fresh library too.
#[gpui::test]
fn a_new_note_starts_with_the_caret_in_its_title(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("new-note-caret");
    let (ws, cx) = open(cx);
    cx.dispatch_action(NewDoc);
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        assert!(ws.current.is_some());
        assert_eq!(ws.renaming, ws.current, "the new note is being titled");
        assert!(ws.rename_field.focus_handle(cx).is_focused(window), "the caret is in the title");
    });
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn show_tab(ws: &Entity<Workspace>, tab: crate::sidebar::SidebarTab, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| {
        ws.sidebar_open = true;
        ws.sidebar_tab = tab;
        cx.notify();
    });
    cx.run_until_parked();
}

fn settings_section(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<crate::settings_overlay::Section> {
    ws.read_with(cx, |ws, _| ws.settings.open.then(|| crate::settings_overlay::SECTIONS[ws.settings.section]))
}

/// The account chip and the gear sit at the foot of every tab; Search is
/// alone at the top (new notes come from the tab row's +, new chats from
/// the AI header's: plus-new-note.md), and no "New note" row is left at
/// the bottom.
#[gpui::test]
fn the_footer_is_under_every_tab_and_search_is_alone_at_the_top(cx: &mut TestAppContext) {
    use crate::sidebar::SidebarTab;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("footer-tabs");
    let (ws, cx) = open(cx);
    for (tab, plus) in [(SidebarTab::Notes, None), (SidebarTab::Chats, None), (SidebarTab::Study, None::<&str>)] {
        show_tab(&ws, tab, cx);
        let chip = cx.debug_bounds("account-chip").unwrap_or_else(|| panic!("the chip on {tab:?}"));
        let gear = cx.debug_bounds("sidebar-settings").unwrap_or_else(|| panic!("the gear on {tab:?}"));
        assert!(gear.left() >= chip.right(), "the gear is right of the chip");
        let search = cx.debug_bounds("sidebar-search-bar").unwrap();
        assert!(chip.top() > search.bottom() + gpui::px(200.), "the chip is at the foot, not the top");
        for id in ["sidebar-new-doc", "sidebar-new-chat"] {
            match cx.debug_bounds(id) {
                Some(b) if Some(id) == plus => {
                    assert!(b.left() >= search.right() && (b.center().y - search.center().y).abs() < gpui::px(2.), "{id} beside Search");
                }
                Some(_) => panic!("{id} shown on {tab:?}"),
                None => assert_ne!(Some(id), plus, "{id} missing on {tab:?}"),
            }
        }
    }
}

/// The gear opens Settings; the menu's Account… opens it on Account; the
/// items that wait for accounts do nothing.
#[gpui::test]
fn the_gear_and_the_account_menu_open_settings(cx: &mut TestAppContext) {
    use crate::settings_overlay::Section;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("footer-menu");
    let (ws, cx) = open(cx);
    show_tab(&ws, crate::sidebar::SidebarTab::Notes, cx);
    click(cx, "sidebar-settings");
    assert!(settings_section(&ws, cx).is_some(), "the gear opens Settings");
    ws.update(cx, |ws, cx| {
        ws.settings.open = false;
        cx.notify();
    });
    cx.run_until_parked();

    click(cx, "account-chip");
    let chip = cx.debug_bounds("account-chip").unwrap();
    let menu = cx.debug_bounds("account-menu").expect("the menu opens");
    assert!(menu.bottom() <= chip.top() + gpui::px(1.), "upwards, above the chip");
    for off in ["account-menu-upgrade", "account-menu-sign-in"] {
        click(cx, off);
        assert!(cx.debug_bounds("account-menu").is_some(), "{off} does nothing: the menu stays");
        assert_eq!(settings_section(&ws, cx), None);
    }
    click(cx, "account-menu-account");
    assert_eq!(settings_section(&ws, cx), Some(Section::Account));
    assert!(cx.debug_bounds("account-menu").is_none(), "the menu closed");
}

/// Escape closes the account menu.
#[gpui::test]
fn escape_closes_the_account_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("footer-escape");
    let (ws, cx) = open(cx);
    show_tab(&ws, crate::sidebar::SidebarTab::Notes, cx);
    click(cx, "account-chip");
    assert!(cx.debug_bounds("account-menu").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("account-menu").is_none());
}

#[test]
fn the_chip_shows_the_macs_name_or_this_mac() {
    assert_eq!(crate::account::shown_name("  Ada Lovelace "), "Ada Lovelace");
    assert_eq!(crate::account::shown_name(""), "This Mac");
    assert_eq!(crate::account::initial("ada"), "A");
    assert_eq!(crate::account::LOCAL_PLAN, "Local \u{b7} Free");
}

/// Scrolling a note with the wheel or trackpad: the list calls the
/// workspace's scroll handler while it still holds its own state, so the
/// handler must not read the list then (it panicked, then aborted, from
/// f53a24d). The view header's hairline still follows the scroll.
#[gpui::test]
fn scrolling_a_note_doesnt_crash_and_the_header_line_follows(cx: &mut TestAppContext) {
    use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("scroll-note");
    let (ws, cx) = open(cx);
    let blocks = (1..=120)
        .map(|i| {
            let mut b = Block::new(BlockId(i), BlockKind::Text);
            b.text = RichText::plain(&format!("Line {i} of a long note."));
            b
        })
        .collect();
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| ed.replace_doc(Document { blocks, ..Document::default() }, cx));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.view_line), "no line at the top");
    let middle = cx.update(|window, _| {
        let s = window.viewport_size();
        gpui::point(s.width / 2., s.height / 2.)
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: middle,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-400.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let top = ws.read_with(cx, |ws, cx| ws.editor.read(cx).list.logical_scroll_top());
    assert!(top.item_ix > 0 || top.offset_in_item > gpui::px(0.), "the note scrolled");
    assert!(ws.read_with(cx, |ws, _| ws.view_line), "the hairline shows once scrolled");
}

/// In a window that isn't the active one (as a scratch run opened
/// behind), one click on the chip (down, then up) opens the menu, and it
/// stays open after the mouse-up; nothing closes it on blur.
#[gpui::test]
fn the_account_menu_opens_and_stays_open_in_a_background_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("footer-background");
    let (ws, cx) = open(cx);
    show_tab(&ws, crate::sidebar::SidebarTab::Notes, cx);
    cx.deactivate_window();
    cx.run_until_parked();
    let chip = cx.debug_bounds("account-chip").unwrap();
    cx.simulate_mouse_down(chip.center(), gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("account-menu").is_some(), "open on the press");
    cx.simulate_mouse_up(chip.center(), gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("account-menu").is_some(), "still open after the release");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.row_menu.is_some_and(|m| m.row == crate::sidebar::RowKey::Account)));
}

/// Two windows' workspaces hold one `Shared` (windows.md §1): a note made
/// through the first is in the second's library, saved once, and on disk.
#[gpui::test]
fn two_workspaces_share_one_library_and_see_each_others_new_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("shared-two-windows");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = second.add_window_view(|window, cx| Workspace::new_in(window, cx));
    bcx.run_until_parked();
    let a_shared = a.read_with(acx, |ws, _| ws.shared.entity_id());
    let b_shared = b.read_with(bcx, |ws, _| ws.shared.entity_id());
    assert_eq!(a_shared, b_shared, "one Shared for both");
    let id = a.update_in(acx, |ws, window, cx| ws.create_doc(None, window, cx));
    acx.run_until_parked();
    b.read_with(bcx, |ws, cx| {
        assert!(ws.lib(cx).contains(id), "the second sees the first's new note");
        assert!(!ws.lib(cx).is_dirty(id), "and it was saved");
    });
    let on_disk = crate::persistence::open_library().expect("the temporary library opens");
    assert!(on_disk.contains(id), "the note is on disk");
}

/// A second window's workspace in the same app as `open`'s.
fn open_second(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.run_until_parked();
    (ws, cx)
}

/// What a sync round does on disk: note `id`'s first paragraph changed,
/// as if from the iPhone.
fn change_on_disk(id: learning_skills_core::DocId, text: &str) {
    let mut disk = crate::persistence::load().expect("the temporary library");
    let mut doc = disk.get(id).cloned().expect("the note");
    doc.blocks[0].text = learning_skills_core::RichText::plain(text);
    disk.set_doc(id, doc);
    crate::persistence::save_changes(&mut disk);
}

fn shown_first_line(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone())
}

/// A round that changed notes (windows.md §1.1, step 2): the library is
/// swapped in once, in Shared, and every window reconciles the note it
/// shows. Two windows showing the changed note both show its new text.
#[gpui::test]
fn after_a_round_every_window_shows_the_changed_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("round-two-windows");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let id = a.read_with(acx, |ws, _| ws.current.expect("a note is shown"));
    b.update_in(bcx, |ws, window, cx| ws.open(id, window, cx));
    bcx.run_until_parked();
    change_on_disk(id, "Changed on the iPhone.");
    let round = crate::phone::Round { changed: true, study: false, conflicts: vec![], from: vec![(id, "iPhone".into())], titles: vec![], merge_lost: vec![], places: vec![], chat_names: vec![], chats_cut: None, opened: vec![], disk_full: false };
    a.update(acx, |ws, cx| ws.after_phone_sync(round, cx));
    acx.run_until_parked();
    bcx.run_until_parked();
    assert_eq!(shown_first_line(&a, acx), "Changed on the iPhone.", "the window that ran the round");
    assert_eq!(shown_first_line(&b, bcx), "Changed on the iPhone.", "and the other window");
    b.read_with(bcx, |ws, cx| assert_eq!(ws.lib(cx).get(id).unwrap().blocks[0].text.text, "Changed on the iPhone."));
}

/// The one place typing could be lost to a round (windows.md §1.1): a
/// round started from window A takes in window B's unsaved typing first,
/// so it reaches the hub, and after the round it's still in B and on disk.
#[gpui::test]
fn a_round_from_one_window_takes_in_the_other_windows_typing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("round-flushes-windows");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    // B shows another note than A, and types in it without saving.
    let a_note = a.read_with(acx, |ws, _| ws.current.expect("a note is shown"));
    let id = b.read_with(bcx, |ws, cx| ws.lib(cx).children(a_note)[0]);
    b.update_in(bcx, |ws, window, cx| ws.open(id, window, cx));
    bcx.run_until_parked();
    b.update(bcx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: 0 }));
            ed.core.insert("Typed in B, not saved.");
        })
    });
    let hub = crate::phone::test_hub();
    let rows = hub.server.hub();
    a.update(acx, |ws, cx| {
        ws.shared.update(cx, |s, cx| { cx.notify(); s.phone_hub = Some(hub) });
        ws.sync_with_phones(cx);
    });
    acx.run_until_parked();
    bcx.run_until_parked();
    let pushed = rows.lock().unwrap().pull_rows(None, 10_000).unwrap().0;
    assert!(pushed.iter().any(|(_, row)| row.contains("Typed in B, not saved.")), "B's typing reached the hub");
    assert!(shown_first_line(&b, bcx).starts_with("Typed in B, not saved."), "and is still in B");
    let disk = crate::persistence::load().expect("the temporary library");
    assert!(disk.get(id).unwrap().blocks[0].text.text.starts_with("Typed in B, not saved."), "and on disk");
    a.update(acx, |ws, cx| {
        if let Some(h) = ws.shared.update(cx, |s, cx| { cx.notify(); s.phone_hub.take() }) {
            h.server.stop();
        }
    });
}

/// Every window's workspace, in the order the windows were opened.
fn workspaces(cx: &mut VisualTestContext) -> Vec<Entity<Workspace>> {
    let mut all: Vec<Entity<Workspace>> = cx.update(|window, cx| {
        let here = window.root::<Workspace>().flatten();
        cx.windows()
            .into_iter()
            .filter_map(|w| cx.update_window(w, |root, _, _| root.downcast::<Workspace>().ok()).unwrap_or(None))
            .chain(here)
            .collect()
    });
    all.dedup();
    all
}

/// A change made in one window redraws the others (windows.md §1.1):
/// they observe `Shared`.
#[gpui::test]
fn a_change_in_one_window_redraws_the_other(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-redraw");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let redraws = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = redraws.clone();
    bcx.update(|_, cx| cx.observe(&b, move |_, _| seen.set(seen.get() + 1)).detach());
    a.update_in(acx, |ws, window, cx| ws.create_doc(None, window, cx));
    acx.run_until_parked();
    bcx.run_until_parked();
    assert!(redraws.get() > 0, "the other window redrew");
}

/// ⌘⇧N: a new window on the note you're on, with that one tab, while the
/// first window keeps its own.
#[gpui::test]
fn new_window_opens_on_the_note_you_are_on(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-new");
    let (a, acx) = open(cx);
    let note = a.read_with(acx, |ws, cx| ws.lib(cx).children(ws.current.unwrap())[0]);
    a.update_in(acx, |ws, window, cx| {
        ws.open(note, window, cx);
        ws.open_in_new_tab(ws.lib(cx).roots()[0], true, window, cx);
    });
    let a_tabs = a.read_with(acx, |ws, _| ws.tabs.len());
    acx.dispatch_action(crate::app::NewWindow);
    acx.run_until_parked();
    let all = workspaces(acx);
    assert_eq!(all.len(), 2, "a second window");
    let b = all.into_iter().find(|w| w != &a).unwrap();
    b.read_with(acx, |ws, cx| {
        assert_eq!(ws.current, Some(note), "on the note you were on");
        assert_eq!(ws.tabs.len(), 1, "with that one tab");
        assert_eq!(ws.editor.read(cx).core.doc.title.text, ws.lib(cx).get(note).unwrap().title.text);
    });
    assert_eq!(a.read_with(acx, |ws, _| (ws.current, ws.tabs.len())), (Some(note), a_tabs), "the first window is as it was");
}

/// Each window is titled by its note: what the Window menu and Mission
/// Control show.
#[gpui::test]
fn the_window_is_titled_by_its_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-title");
    let (a, acx) = open(cx);
    let title = a.read_with(acx, |ws, cx| ws.lib(cx).get(ws.current.unwrap()).unwrap().title.text.clone());
    acx.run_until_parked();
    // The test window doesn't keep a title: the one last given is checked.
    assert_eq!(a.read_with(acx, |ws, _| ws.window_title.clone()), title);
}

/// Closing a window that isn't the last: what's typed in it is saved, the
/// other window stays, and the session kept is the first window's.
#[gpui::test]
fn closing_a_second_window_saves_it_and_keeps_the_first_windows_session(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-close");
    let (a, acx) = open(cx);
    a.update(acx, |ws, cx| ws.save_session(cx));
    let tabs_before = crate::persistence::read_meta(crate::tabs::META_KEY);
    acx.dispatch_action(crate::app::NewWindow);
    acx.run_until_parked();
    let b = workspaces(acx).into_iter().find(|w| w != &a).unwrap();
    let other = a.read_with(acx, |ws, cx| ws.lib(cx).children(ws.current.unwrap())[0]);
    let id = b.update(acx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: 0 }));
            ed.core.insert("Typed in the second window.");
        });
        ws.current.unwrap()
    });
    let _ = other;
    let bw = acx.update(|_, cx| cx.windows().into_iter().find(|w| cx.update_window(*w, |root, _, _| root.entity_id() == b.entity_id()).unwrap_or(false)).unwrap());
    acx.update(|_, cx| bw.update(cx, |_, window, cx| window.dispatch_action(Box::new(crate::app::CloseWindow), cx)).unwrap());
    acx.run_until_parked();
    assert_eq!(workspaces(acx).len(), 1, "the first window stays");
    let disk = crate::persistence::load().unwrap();
    assert!(disk.get(id).unwrap().blocks[0].text.text.starts_with("Typed in the second window."), "saved first");
    assert_eq!(crate::persistence::read_meta(crate::tabs::META_KEY), tabs_before, "the first window's tabs are the ones kept");
}

/// A blank note made in one window and also shown in another isn't
/// removed when that other window closes: the first still shows it.
#[gpui::test]
fn closing_a_window_keeps_a_blank_note_another_window_shows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-blank");
    let (a, acx) = open(cx);
    let id = a.update_in(acx, |ws, window, cx| ws.create_doc(None, window, cx));
    acx.dispatch_action(crate::app::NewWindow);
    acx.run_until_parked();
    let b = workspaces(acx).into_iter().find(|w| w != &a).unwrap();
    assert_eq!(b.read_with(acx, |ws, _| ws.current), Some(id));
    let bw = acx.update(|_, cx| cx.windows().into_iter().find(|w| cx.update_window(*w, |root, _, _| root.entity_id() == b.entity_id()).unwrap_or(false)).unwrap());
    acx.update(|_, cx| bw.update(cx, |_, window, cx| window.dispatch_action(Box::new(crate::app::CloseWindow), cx)).unwrap());
    acx.run_until_parked();
    assert!(a.read_with(acx, |ws, cx| ws.lib(cx).contains(id)), "the blank note the first window shows is kept");
}

/// A round started from inside a window's own update (a click in the
/// iPhone panel turning sync on): the loop over windows skips that window
/// instead of panicking, and still takes in the other window's typing.
#[gpui::test]
fn a_round_started_by_a_click_reaches_the_other_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("round-from-click");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let a_note = a.read_with(acx, |ws, _| ws.current.expect("a note is shown"));
    let id = b.read_with(bcx, |ws, cx| ws.lib(cx).children(a_note)[0]);
    b.update_in(bcx, |ws, window, cx| ws.open(id, window, cx));
    bcx.run_until_parked();
    b.update(bcx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let block = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: 0 }));
            ed.core.insert("Typed before the click.");
        })
    });
    let hub = crate::phone::test_hub();
    let rows = hub.server.hub();
    // `update_in`: inside window A's update, as a click handler runs.
    a.update_in(acx, |ws, _, cx| {
        ws.shared.update(cx, |s, _| s.phone_hub = Some(hub));
        ws.sync_with_phones(cx);
    });
    acx.run_until_parked();
    bcx.run_until_parked();
    let pushed = rows.lock().unwrap().pull_rows(None, 10_000).unwrap().0;
    assert!(pushed.iter().any(|(_, row)| row.contains("Typed before the click.")), "B's typing reached the hub");
    a.update(acx, |ws, cx| {
        if let Some(h) = ws.shared.update(cx, |s, _| s.phone_hub.take()) {
            h.server.stop();
        }
    });
}

/// The view header's ⋯ menu, opened with two windows up, is drawn and
/// stays open after another window changes the shared library.
#[gpui::test]
fn the_view_menu_stays_open_with_two_windows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-view-menu");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    a.update(acx, |ws, cx| {
        ws.options_menu = Some(gpui::point(gpui::px(600.), gpui::px(40.)));
        cx.notify();
    });
    acx.run_until_parked();
    assert!(acx.debug_bounds("opt-spelling").is_some(), "the menu is drawn");
    b.update_in(bcx, |ws, window, cx| ws.create_doc(None, window, cx));
    bcx.run_until_parked();
    acx.run_until_parked();
    assert!(a.read_with(acx, |ws, _| ws.options_menu.is_some()), "still open");
    assert!(acx.debug_bounds("opt-spelling").is_some(), "and still drawn");
}

/// A real click on the view header's ⋯, with two windows up, opens it.
#[gpui::test]
fn clicking_the_view_menu_opens_it_with_two_windows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("windows-view-click");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (_b, _bcx) = open_second(&mut second);
    acx.run_until_parked();
    let at = acx.debug_bounds("ed-opts").expect("the ⋯ button is drawn").center();
    acx.simulate_click(at, gpui::Modifiers::none());
    acx.run_until_parked();
    assert!(a.read_with(acx, |ws, _| ws.options_menu.is_some()), "the click opened it");
    assert!(acx.debug_bounds("opt-spelling").is_some(), "and it's drawn");
}

// ---- the one AI chat (windows.md §5) ----

use crate::agent_panel::{ClaudeEvent, Line};
use crate::chat::{Busy, RunEvent, TurnEvent};

/// A fake `claude` run for the next turn: what the test sends on the
/// returned channel is what the turn reads (no real `claude` runs).
fn fake_run(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> async_channel::Sender<RunEvent> {
    let (tx, rx) = async_channel::unbounded();
    ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
    tx
}

fn send_from(ws: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.set_agent_text(text, cx);
        ws.send_agent_message(window, cx);
    });
    cx.run_until_parked();
}

fn log_of(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Line> {
    ws.read_with(cx, |ws, cx| ws.chat.read(cx).agent_log.clone())
}

/// One chat for the app: a message sent in A, and the reply streamed to
/// it, are in B's panel too (B draws a view of the reply).
#[gpui::test]
fn a_message_sent_from_one_window_shows_in_the_other(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-two-windows");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    b.update(bcx, |ws, cx| {
        ws.agent_open = true;
        cx.notify();
    });
    let tx = fake_run(&a, acx);
    send_from(&a, "Hello from A", acx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("Hi, ".into()))).unwrap();
    acx.run_until_parked();
    bcx.run_until_parked();
    assert!(b.read_with(bcx, |ws, _| ws.reply_views.get(&1).is_some_and(|v| v.source == "Hi, ")), "B draws the reply while it streams");
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("both windows.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    bcx.run_until_parked();
    // The prompt is about A's open note (its uid passed to `start`).
    let slug = a.read_with(acx, |ws, cx| ws.lib(cx).slug(ws.current.unwrap()).unwrap().to_string());
    let prompt = a.read_with(acx, |ws, cx| ws.chat.read(cx).prompts[0].clone());
    assert!(prompt.contains(&format!("- slug: {slug}\n")) && prompt.ends_with("User message:\nHello from A"), "{prompt}");
    // With what's on screen in A, short: its note and the trust level.
    let line = prompt.lines().find(|l| l.starts_with("# On screen now (get_context, short): ")).expect("the screen line");
    let c: serde_json::Value = serde_json::from_str(line.split_once(": ").unwrap().1).unwrap();
    assert_eq!(c["note"]["slug"].as_str(), Some(slug.as_str()));
    assert!(c["trust"].is_string(), "{c}");
    let log = log_of(&b, bcx);
    assert!(matches!(&log[..], [Line::User(u), Line::Assistant(r)] if u == "Hello from A" && r == "Hi, both windows."), "{log:?}");
    assert!(b.read_with(bcx, |ws, _| ws.reply_views.get(&1).is_some_and(|v| v.source == "Hi, both windows.")), "B draws the reply");
    assert!(!b.read_with(bcx, |ws, cx| ws.chat.read(cx).busy()));
}

/// The turn runs on the one chat, not on the window that started it:
/// closing that window doesn't drop the rest of the reply, and the chat
/// is saved with it.
#[gpui::test]
fn a_turn_keeps_running_when_its_window_closes(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-close-window");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let tx = fake_run(&b, bcx);
    send_from(&b, "Started in B", bcx);
    bcx.update(|window, cx| window.dispatch_action(Box::new(crate::app::CloseWindow), cx));
    bcx.run_until_parked();
    assert_eq!(workspaces(acx).len(), 1, "B is closed");
    // The reply comes after B is gone.
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("The whole reply.".into()))).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    let log = log_of(&a, acx);
    assert!(matches!(log.last(), Some(Line::Assistant(r)) if r == "The whole reply."), "A shows the full reply: {log:?}");
    let saved = crate::persistence::list_chats();
    assert_eq!(saved.len(), 1, "the chat is saved");
    let lines = crate::persistence::load_chat(saved[0].id);
    assert!(lines.iter().any(|l| matches!(l, Line::Assistant(r) if r == "The whole reply.")), "with the reply: {lines:?}");
}

/// One turn at a time, app-wide: `start` while busy is refused, and
/// sending from the other window adds nothing.
#[gpui::test]
fn only_one_turn_at_a_time(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-one-turn");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let tx = fake_run(&a, acx);
    send_from(&a, "First", acx);
    assert!(a.read_with(acx, |ws, cx| ws.chat.read(cx).busy()));
    let again = a.update(acx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "Again".into(), None, cx)));
    assert!(matches!(again, Err(Busy)));
    let before = log_of(&a, acx).len();
    send_from(&b, "From B meanwhile", bcx);
    assert_eq!(log_of(&b, bcx).len(), before, "nothing added");
    assert_eq!(b.read_with(bcx, |ws, cx| ws.agent_text(cx)), "From B meanwhile", "B's text stays in its composer");
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    assert!(!a.read_with(acx, |ws, cx| ws.chat.read(cx).busy()));
}

/// The relay's hook: every live subscriber gets the turn's events in
/// order; a closed one is dropped.
#[gpui::test]
fn a_turns_events_reach_every_subscriber(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-subscribers");
    let (a, acx) = open(cx);
    let (one, two, gone) = a.update(acx, |ws, cx| ws.chat.update(cx, |c, _| (c.subscribe(), c.subscribe(), c.subscribe())));
    drop(gone);
    let tx = fake_run(&a, acx);
    let id = a.update(acx, |ws, cx| ws.chat.update(cx, |c, cx| c.start(None, "Hi".into(), None, cx)));
    assert!(id.is_ok());
    for ev in [
        RunEvent::Claude(ClaudeEvent::Delta("a".into())),
        RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__read_note".into())),
        RunEvent::Claude(ClaudeEvent::Delta("b".into())),
        RunEvent::Done,
    ] {
        tx.send_blocking(ev).unwrap();
    }
    acx.run_until_parked();
    let want = vec![TurnEvent::Text("a".into()), TurnEvent::Tool { name: "read_note".into(), label: None }, TurnEvent::Text("b".into()), TurnEvent::Done];
    for rx in [one, two] {
        let got: Vec<TurnEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(got, want);
    }
    assert_eq!(a.read_with(acx, |ws, cx| ws.chat.read(cx).subscribers.len()), 2, "the closed one is dropped");
}

/// A window at the end of the chat follows a reply streaming in, though
/// it's the other window that sent it (B showed ↓ instead).
#[gpui::test]
fn the_other_window_follows_a_reply_streaming_in(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-follow-other");
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    for (ws, cx) in [(&a, &mut *acx), (&b, &mut *bcx)] {
        ws.update(cx, |ws, cx| {
            ws.agent_open = true;
            cx.notify();
        });
        cx.run_until_parked();
    }
    let tx = fake_run(&a, acx);
    send_from(&a, "Write a long reply.", acx);
    bcx.run_until_parked();
    let para = "A line of the reply that is long enough to wrap in the panel. ".repeat(4);
    // Pieces arrive faster than B draws (it's behind, at a lower frame
    // rate): B lays out only after every few.
    for i in 0..40 {
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta(format!("{para}\n\n")))).unwrap();
        acx.run_until_parked();
        if i % 5 == 4 {
            bcx.run_until_parked();
        }
    }
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    bcx.run_until_parked();
    let tall = b.read_with(bcx, |ws, _| f32::from(ws.agent_scroll.max_offset().y));
    assert!(tall > 100., "the reply is taller than the panel: {tall}");
    assert!(a.read_with(acx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "A, which sent it, is at the end");
    assert!(b.read_with(bcx, |ws, _| crate::agent_panel::at_bottom(&ws.agent_scroll)), "and so is B");
}

/// A tool call before any reply text leaves no "…" above its line, and a
/// reply that comes only as the run's result (no streamed text) still
/// shows after the tool line.
#[gpui::test]
fn a_tool_line_leaves_no_placeholder_and_the_result_still_shows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-tool-line");
    let (a, acx) = open(cx);
    let tx = fake_run(&a, acx);
    send_from(&a, "Make a note.", acx);
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::ToolUse("mcp__learning-skills-app__create_note".into()))).unwrap();
    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Result { text: "Made it.".into(), is_error: false, session: None, resume_failed: false })).unwrap();
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    let log = log_of(&a, acx);
    assert!(
        matches!(log.as_slice(), [Line::User(u), Line::System(t), Line::Assistant(r)] if u == "Make a note." && t == "→ create_note" && r == "Made it."),
        "no empty reply above the tool line, and the result after it: {log:?}"
    );
}

/// Clicks the centre of `selector` in a window drawn in dark, and reports
/// whether `drawn` (a menu item) is then drawn.
fn click_opens_in_dark(cx: &mut TestAppContext, name: &str, selector: &'static str, drawn: &'static str) -> bool {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta("appearance", "dark");
    let was = crate::theme::dark();
    let (_a, acx) = open(cx);
    acx.run_until_parked();
    assert!(crate::theme::dark(), "the window is dark");
    let at = acx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    acx.simulate_click(at, gpui::Modifiers::none());
    acx.run_until_parked();
    let open = acx.debug_bounds(drawn).is_some();
    crate::theme::set_dark(was);
    open
}

/// In dark, a click on the view header's ⋯ opens its menu (owner's Mac is
/// in dark; it didn't).
#[gpui::test]
fn in_dark_the_view_menu_opens(cx: &mut TestAppContext) {
    assert!(click_opens_in_dark(cx, "dark-view-menu", "ed-opts", "opt-spelling"));
}

/// In dark, a click on the account chip opens its menu.
#[gpui::test]
fn in_dark_the_account_menu_opens(cx: &mut TestAppContext) {
    assert!(click_opens_in_dark(cx, "dark-account-menu", "account-chip", "account-menu-settings"));
}

/// A theme switch made in one window redraws the other too: the look is
/// app-wide, so B mustn't keep the old colours until something else
/// redraws it.
#[gpui::test]
fn a_theme_switch_redraws_every_window(cx: &mut TestAppContext) {
    use crate::settings_overlay::SettingsHost as _;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("theme-all-windows");
    let was = crate::theme::dark();
    let mut second = cx.clone();
    let (a, acx) = open(cx);
    let (b, bcx) = open_second(&mut second);
    let redraws = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = redraws.clone();
    let b_editor = b.read_with(bcx, |ws, _| ws.editor.clone());
    bcx.update(|_, cx| cx.observe(&b_editor, move |_, _| seen.set(seen.get() + 1)).detach());
    let to = if was { crate::settings::Appearance::Light } else { crate::settings::Appearance::Dark };
    a.update_in(acx, |ws, window, cx| ws.apply_setting(&crate::settings::Change::Appearance(to), window, cx));
    acx.run_until_parked();
    bcx.run_until_parked();
    crate::theme::set_dark(was);
    assert!(redraws.get() > 0, "B's note redrew in the new look");
}

/// The one chat's prompt goes through the AI's locks (the b4 merge): a
/// message sent while a locked note is open tells Claude only that a
/// locked note is open, never its body.
#[gpui::test]
fn a_message_sent_on_a_locked_note_keeps_its_body_out_of_the_prompt(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-locked-note");
    let (a, acx) = open(cx);
    let (id, body) = a.read_with(acx, |ws, cx| {
        let id = ws.current.expect("a note is shown");
        (id, ws.lib(cx).get(id).unwrap().blocks[0].text.text.clone())
    });
    assert!(!body.is_empty());
    crate::persistence::with_conn(|c| crate::ai_lock::set_locked_in(c, &[id], true).unwrap());
    let tx = fake_run(&a, acx);
    send_from(&a, "What does this note say?", acx);
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    let prompts = a.read_with(acx, |ws, cx| ws.chat.read(cx).prompts.clone());
    let p = prompts.last().expect("a prompt was sent");
    assert!(p.contains(crate::ai_lock::LOCKED_OPEN), "it says a locked note is open");
    assert!(!p.contains(&body), "and not what's in it");
}

/// A locked note open while you send: the prompt says only that a locked
/// note is open, in the screen line too (no title, no slug).
#[gpui::test]
fn the_screen_line_never_names_a_locked_open_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("chat-screen-locked");
    let (a, acx) = open(cx);
    let (id, title, slug) = a.read_with(acx, |ws, cx| {
        let id = ws.current.unwrap();
        (id, ws.lib(cx).get(id).unwrap().title.text.clone(), ws.lib(cx).slug(id).unwrap().to_string())
    });
    crate::persistence::with_conn(|c| {
        crate::ai_lock_ui::set_in(c, &[id], true).unwrap();
    });
    let tx = fake_run(&a, acx);
    send_from(&a, "What's this?", acx);
    tx.send_blocking(RunEvent::Done).unwrap();
    acx.run_until_parked();
    let prompt = a.read_with(acx, |ws, cx| ws.chat.read(cx).prompts[0].clone());
    let line = prompt.lines().find(|l| l.starts_with("# On screen now")).expect("the screen line");
    assert!(line.contains(crate::ai_context::LOCKED_OPEN), "{line}");
    assert!(!prompt.contains(&title) && !prompt.contains(&slug), "{prompt}");
}

/// The title bar's iPhone button, then "Turn on" in its card, clicked:
/// the hub starts and listens (ui-researcher saw it not start).
#[gpui::test]
fn turn_on_in_the_iphone_card_starts_the_hub(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("phone-turn-on");
    let (a, acx) = open(cx);
    acx.run_until_parked();
    let at = acx.debug_bounds("toggle-phone").expect("the iPhone button is drawn").center();
    acx.simulate_click(at, gpui::Modifiers::none());
    acx.run_until_parked();
    let at = acx.debug_bounds("phone-switch").expect("the card's switch is drawn").center();
    acx.simulate_click(at, gpui::Modifiers::none());
    acx.run_until_parked();
    let port = a.read_with(acx, |ws, cx| ws.sh(cx).phone_hub.as_ref().map(|h| h.server.port));
    let port = port.expect("the hub is on");
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok(), "it listens on port {port}");
    assert!(a.read_with(acx, |ws, _| ws.phone_panel), "the card stays open");
    assert_eq!(crate::persistence::read_meta(crate::phone::META_ON).as_deref(), Some("1"));
    a.update(acx, |ws, cx| ws.set_phone_hub(false, cx));
}

/// The hub left on past its first tick (3 s): the tick reaches the
/// workspace on its own executor, not from a thread of its own (GPUI's
/// test scheduler fails a test woken from another thread; the real app
/// wakes the same way).
#[gpui::test]
fn the_hub_ticks_on_the_app_s_own_clock(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("phone-ticks");
    let (a, acx) = open(cx);
    acx.run_until_parked();
    a.update(acx, |ws, cx| ws.set_phone_hub(true, cx));
    acx.run_until_parked();
    assert!(a.read_with(acx, |ws, cx| ws.sh(cx).phone_hub.is_some()), "the hub is on");
    // Real time past a tick, the task waiting for a wake meanwhile.
    std::thread::sleep(std::time::Duration::from_millis(3500));
    acx.run_until_parked();
    // A note saved straight to the library, which wakes nothing: the
    // next tick's round takes it to the hub.
    let rows = |acx: &mut gpui::VisualTestContext| a.read_with(acx, |ws, cx| ws.sh(cx).phone_hub.as_ref().unwrap().server.hub().lock().unwrap().pull_rows(None, 1000).unwrap().0.len());
    let before = rows(acx);
    {
        let conn = crate::persistence::open().unwrap();
        let mut lib = learning_skills_store::read_library(&conn).unwrap();
        let id = lib.add_for_tests("SYNC TEST ticked", None);
        lib.mark_dirty(id);
        learning_skills_store::save_changes_in(&conn, &mut lib, learning_skills_store::now()).unwrap();
    }
    acx.run_until_parked();
    assert_eq!(rows(acx), before, "no round before the tick");
    acx.executor().advance_clock(std::time::Duration::from_secs(4));
    acx.run_until_parked();
    assert!(rows(acx) > before, "the tick's round pushed the note");
    a.update(acx, |ws, cx| ws.set_phone_hub(false, cx));
    acx.run_until_parked();
}

/// Pair an iPhone…, then Cancel: the card goes back to Pair an iPhone…,
/// not "This code has expired."
#[gpui::test]
fn cancelling_a_pairing_code_is_not_an_expired_code(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("phone-cancel-code");
    let (a, acx) = open(cx);
    acx.run_until_parked();
    a.update(acx, |ws, cx| {
        ws.shared.update(cx, |s, _| s.phone_hub = Some(crate::phone::test_hub()));
        ws.pair_phone(cx);
    });
    let state = |a: &gpui::Entity<crate::app::Workspace>, acx: &mut gpui::VisualTestContext| {
        a.read_with(acx, |ws, cx| {
            let h = ws.sh(cx).phone_hub.as_ref().unwrap();
            crate::phone::pair_state(h.server.code(), h.pairing.as_deref(), &h.server.devices())
        })
    };
    assert!(matches!(state(&a, acx), crate::phone::PairState::Code(..)), "a code shows");
    a.update(acx, |ws, cx| ws.cancel_pairing_code(cx));
    assert_eq!(state(&a, acx), crate::phone::PairState::Idle, "back to Pair an iPhone…");
}
