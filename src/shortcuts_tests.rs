//! Settings › Shortcuts (keys-page-and-q.md): generated from what's
//! bound, so nothing bound is left off and nothing listed is unbound.

use crate::shortcuts::{APP_KEYS, Group, Row, matches, rows, shown};
use gpui::{App, Focusable, TestAppContext};

/// The app's keys, bound as at launch (the app menu's too), with a data
/// folder of the test's own (`name`).
fn bound(cx: &mut TestAppContext, name: &str) -> crate::persistence::TestDir {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::use_test_dir(&dir.0);
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
        crate::app_menu(cx);
    });
    dir
}

fn all(cx: &mut TestAppContext) -> Vec<Row> {
    cx.update(|cx: &mut App| rows(cx))
}

/// Every binding in the places the page covers, as written (`cmd-k`),
/// with its context.
fn bindings(cx: &mut TestAppContext) -> Vec<(String, Option<String>, String)> {
    cx.update(|cx: &mut App| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .map(|b| {
                let typed = b.keystrokes().iter().map(|k| k.inner().unparse(gpui::OperatingSystem::Mac)).collect::<Vec<_>>().join(" ");
                (typed, b.predicate().map(|p| p.to_string()), b.action().name().to_string())
            })
            .collect()
    })
}

/// The page covers keys bound everywhere and in the window, the panels'
/// and the cards' keys, and the editor's ⌘ and ⌥ keys (its plain keys
/// and Vim's are a text field's and Vim's own).
fn covered(typed: &str, context: Option<&str>) -> bool {
    match context {
        None | Some("Workspace" | "PanelKeys" | "QueryCardList" | "QueryCard > TextField") => true,
        Some("Editor" | "EditorVim") => typed.contains("cmd-") || typed.contains("alt-") || typed.contains("f10"),
        _ => false,
    }
}

#[gpui::test]
fn nothing_bound_is_missing_from_the_page(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-missing");
    let rows = all(cx);
    let mut missing = Vec::new();
    for (typed, context, action) in bindings(cx) {
        if !covered(&typed, context.as_deref()) {
            continue;
        }
        // The key that was Back only says where Back went, for one
        // release (`moved_keys`): not a key to learn.
        if action == "workspace::BackKeyMoved" {
            continue;
        }
        if !rows.iter().any(|r| r.typed.contains(&typed)) {
            missing.push(format!("{typed} ({action}, {context:?})"));
        }
    }
    assert!(missing.is_empty(), "bound but not on the page: {missing:#?}");
}

#[gpui::test]
fn every_catalog_command_with_a_key_is_there_once_with_its_keys(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-catalog");
    let rows = all(cx);
    let catalog: Vec<(String, (&str, serde_json::Value))> = cx.update(|cx: &mut App| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter_map(|b| {
                let found = crate::app::commands::for_action(b.action())?;
                Some((b.keystrokes().iter().map(|k| k.inner().unparse(gpui::OperatingSystem::Mac)).collect::<Vec<_>>().join(" "), found))
            })
            .collect()
    });
    assert!(catalog.len() > 30, "{}", catalog.len());
    for (typed, (id, _)) in &catalog {
        let with: Vec<&Row> = rows.iter().filter(|r| r.typed.contains(typed)).collect();
        assert_eq!(with.len(), 1, "{typed} ({id}) is on one line: {with:?}");
    }
    // One line per command: ⌃⇥ and ⌘⇧] together on "Next tab".
    let next: Vec<&Row> = rows.iter().filter(|r| r.name == "Next tab").collect();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].keys, ["\u{2303}\u{21e5}", "\u{21e7}\u{2318}]"]);
    assert_eq!(next[0].group, Group::Tabs);
}

/// Each key a table lists is bound to its action, in its context.
#[gpui::test]
fn every_key_a_table_lists_is_bound(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-tables");
    let tables = [APP_KEYS, crate::editor::SHOWN_KEYS, crate::list_keys::SHOWN_KEYS, crate::app::focus_keys::SHOWN_KEYS];
    let all = bindings(cx);
    for s in tables.iter().flat_map(|t| t.iter()) {
        for k in s.keys {
            let k = crate::shortcuts::normal(k);
            let ok = all.iter().any(|(typed, context, action)| *typed == k && action == s.action && context.as_deref() == s.context);
            assert!(ok, "{} ({k}): no {} bound in {:?}", s.name, s.action, s.context);
        }
    }
}

#[gpui::test]
fn keys_are_drawn_as_the_menu_bar_draws_them(cx: &mut TestAppContext) {
    let _ = cx;
    let k = |s: &'static str| crate::shortcuts::mac_typed(s);
    assert_eq!(k("cmd-k"), "\u{2318}K");
    assert_eq!(k("cmd-alt-r"), "\u{2325}\u{2318}R");
    assert_eq!(k("cmd-shift-t"), "\u{21e7}\u{2318}T");
    assert_eq!(k("ctrl-shift-tab"), "\u{2303}\u{21e7}\u{21e5}");
    assert_eq!(k("ctrl-w h"), "\u{2303}W h");
    assert_eq!(k("shift-g"), "G", "Vim's G");
    assert_eq!(k("g g"), "g g");
    assert_eq!(k("shift-f10"), "\u{21e7}F10");
    assert_eq!(k("escape"), "\u{238b}");
    assert_eq!(k("enter"), "\u{21a9}");
}

/// His ask: the right panel's keys and the search, found by a word.
#[gpui::test]
fn the_right_panel_and_search_are_found_by_a_word(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-right");
    let found = |q: &str, cx: &mut TestAppContext| -> Vec<String> { cx.update(|cx: &mut App| shown(q, cx)).into_iter().flat_map(|r| r.keys).collect() };
    let right = found("right", cx);
    for want in ["\u{21e7}\u{2318}R", "\u{2325}\u{2318}R", "\u{2423} r"] {
        assert!(right.contains(&want.to_string()), "\u{201C}right\u{201D} finds {want}: {right:?}");
    }
    assert!(found("search", cx).contains(&"\u{2318}K".to_string()));
    assert!(found("cmd-k", cx).contains(&"\u{2318}K".to_string()), "by the key as typed");
    assert!(found("\u{2318}k", cx).contains(&"\u{2318}K".to_string()), "by the key as drawn");
    assert!(found("zzqx no such", cx).is_empty());
}

#[gpui::test]
fn the_leader_rows_are_the_vim_leader_group(cx: &mut TestAppContext) {
    use learning_skills_core::editor::vim::LEADER_KEYS;
    let _dir = bound(cx, "sc-leader");
    let rows = all(cx);
    let leader: Vec<&Row> = rows.iter().filter(|r| r.group == Group::VimLeader).collect();
    // The tree's (␣zk ␣zj) sit in the "Note tree" group, with its other keys.
    let tree = |k: &&learning_skills_core::editor::vim::LeaderKey| matches!(k.does, learning_skills_core::editor::vim::LeaderDo::Run { id, .. } if id.starts_with("tree."));
    let own: Vec<_> = LEADER_KEYS.iter().filter(|k| !tree(k)).collect();
    assert_eq!(leader.len(), own.len());
    for k in LEADER_KEYS.iter().filter(tree) {
        assert!(rows.iter().any(|r| r.group == Group::NoteTree && r.name == k.title), "{} in Note tree", k.keys);
    }
    for (r, k) in leader.iter().zip(own) {
        assert_eq!(r.name, k.title);
        let spaced: Vec<String> = k.keys.chars().map(|c| c.to_string()).collect();
        assert_eq!(r.keys, [format!("\u{2423} {}", spaced.join(" "))]);
    }
    assert!(matches(leader[0], "vim leader"), "by the group's name");
}

/// The page in Settings: its search field filters what's drawn.
#[gpui::test]
fn the_page_draws_the_groups_and_its_search_filters_them(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = crate::leader_keys_tests::open(cx, "shortcuts-page");
    cx.update(|_, cx| crate::app_menu(cx));
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Shortcuts), window, cx));
    cx.run_until_parked();
    for g in crate::shortcuts::GROUPS {
        let id: &'static str = format!("shortcuts-group-{}", g.title()).leak();
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    assert!(cx.debug_bounds("shortcut-Show or hide the right panel").is_some(), "␣r's row");
    let field = ws.read_with(cx, |ws, _| crate::settings_overlay::SettingsHost::settings(ws).shortcuts_field.clone());
    cx.update(|window, cx| {
        let f = field.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_input("right panel");
    cx.run_until_parked();
    assert!(cx.debug_bounds("shortcuts-group-Editor").is_none(), "filtered");
    assert!(cx.debug_bounds("shortcut-Show or hide the right panel").is_some());
    cx.simulate_input(" zzqx");
    cx.run_until_parked();
    assert!(cx.debug_bounds("shortcuts-none").is_some());
}

/// The tab bar's keys (tab-focus): ⌘⌥T from the catalog, x and Ctrl+W k
/// from the panel keys, in Tabs and Panels.
#[gpui::test]
fn the_tab_bar_keys_are_listed(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-tabs");
    let rows = all(cx);
    let has = |k: &str, g: Group| rows.iter().any(|r| r.group == g && r.keys.iter().any(|d| d == k));
    assert!(has("\u{2325}\u{2318}T", Group::Panels), "⌘⌥T");
    assert!(has("x", Group::Tabs));
    assert!(has("\u{2303}W k", Group::Panels));
    assert!(has("\u{2303}W j", Group::Panels));
}

/// Space folds or unfolds the row in a panel with the keys
/// (panel-space-fold.md).
#[gpui::test]
fn space_to_fold_is_listed(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-space-fold");
    let rows = all(cx);
    assert!(rows.iter().any(|r| r.group == Group::VimPanel && r.name == "Fold or unfold" && r.keys.iter().any(|d| d == "Space")));
}

/// gg and G are on the page for the panels, as for ⌘K's list.
#[gpui::test]
fn gg_and_shift_g_are_listed_for_the_panels(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-gg");
    let rows = all(cx);
    for (name, keys) in [("The first row", "g g"), ("The last row", "\u{21e7}G")] {
        let _ = keys;
        assert!(rows.iter().any(|r| r.group == Group::VimPanel && r.name == name), "{name} in Vim panel keys");
    }
}

/// Settings' own ⌘F (its search across pages) is on the page.
#[gpui::test]
fn settings_search_is_listed(cx: &mut gpui::TestAppContext) {
    let r = APP_KEYS.iter().find(|s| s.name == "Search settings").expect("listed");
    assert_eq!((r.keys, r.action, r.context), (&["cmd-f"][..], "settings_overlay::SettingsSearch", Some("SettingsOverlay")));
    let _ = cx;
}

// ---- the key shown beside a command (shortcuts-rework.md, step 2) ----

use crate::design::tooltip;
use crate::shortcuts::{key_of, key_of_command};
use gpui::VisualTestContext;

gpui::actions!(shortcuts_tests, [NoKey]);

/// A key as the menu bar draws it.
pub(crate) fn drawn(keys: &'static str) -> Option<String> {
    Some(crate::shortcuts::mac_typed(keys))
}

#[gpui::test]
fn key_of_is_the_first_key_bound_as_drawn(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-key-of");
    cx.update(|cx: &mut App| {
        assert_eq!(key_of(&crate::app::NewDoc, cx).as_deref(), Some("\u{2318}N"));
        assert_eq!(key_of(&NoKey, cx), None, "nothing bound: no key");
        assert_eq!(key_of_command("nav.back", None, cx), key_of(&crate::app::NavBack, cx));
        assert!(key_of_command("nav.back", None, cx).is_some());
        assert_eq!(key_of_command("tab.go", Some(9), cx).as_deref(), Some("\u{2318}9"));
        assert_eq!(key_of_command("no.such", None, cx), None);
        // A sequence: its keys a space apart.
        cx.bind_keys([gpui::KeyBinding::new("ctrl-w h", NoKey, None)]);
        assert_eq!(key_of(&NoKey, cx).as_deref(), Some("\u{2303}W h"));
    });
}

/// The tooltip of the element `selector` names, once the pointer has
/// rested on it for `tooltip::DELAY`: its words and its key.
pub(crate) fn tip_of(cx: &mut VisualTestContext, selector: &'static str) -> (String, Option<String>) {
    // Off it first, so a tooltip already up goes.
    cx.simulate_mouse_move(gpui::point(gpui::px(400.), gpui::px(400.)), None, gpui::Modifiers::none());
    cx.run_until_parked();
    tooltip::forget_shown();
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.executor().advance_clock(tooltip::DELAY);
    cx.run_until_parked();
    tooltip::last_shown().unwrap_or_else(|| panic!("{selector} shows a tooltip"))
}

fn key_in(cx: &mut VisualTestContext, action: &dyn gpui::Action) -> Option<String> {
    let key = cx.update(|_, cx| key_of(action, cx)).map(|k| k.to_string());
    assert!(key.is_some(), "{} has a key", action.name());
    key
}

/// Back and Forward show their keys, read from the keymap (none was
/// shown before); More has none.
#[gpui::test]
fn back_and_forward_show_the_keys_bound_to_them(cx: &mut TestAppContext) {
    let (_dir, _ws, _, cx) = crate::leader_keys_tests::open(cx, "sc-tip-nav");
    let back = cx.update(|_, cx| key_of_command("nav.back", None, cx)).map(|k| k.to_string());
    assert!(back.is_some(), "Back has a key");
    assert_eq!(tip_of(cx, "ed-back"), ("Back".to_string(), back));
    let forward = key_in(cx, &crate::app::NavForward);
    assert_eq!(tip_of(cx, "ed-fwd"), ("Forward".to_string(), forward));
    assert_eq!(tip_of(cx, "ed-opts"), ("More".to_string(), None));
}

/// The title row's toggles and the tab row's buttons show the key that
/// is bound, whichever it is: bind another and the tooltip follows.
#[gpui::test]
fn a_title_row_tooltip_follows_its_binding(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = crate::leader_keys_tests::open(cx, "sc-tip-rebind");
    ws.update_in(cx, |ws, window, cx| {
        let b = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST B", Some(a)).unwrap());
        ws.open_in_new_tab(b, true, window, cx);
    });
    cx.run_until_parked();
    let shown = key_in(cx, &crate::app::ToggleSidebar);
    assert_eq!(tip_of(cx, "toggle-sidebar"), ("Toggle sidebar".to_string(), shown));
    let shown = key_in(cx, &crate::app::ToggleLive);
    assert_eq!(tip_of(cx, "toggle-live"), ("Live voice".to_string(), shown));
    let shown = key_in(cx, &crate::app::ToggleSubtree);
    assert_eq!(tip_of(cx, "toggle-subtree"), ("Notes under this one".to_string(), shown));
    assert_eq!(tip_of(cx, "toggle-phone"), ("Sync with iPhone".to_string(), None));
    let shown = key_in(cx, &crate::app::NewDoc);
    assert_eq!(tip_of(cx, "tab-new-0"), ("New Note".to_string(), shown));
    let shown = key_in(cx, &crate::app::CloseTab);
    let active = ws.read_with(cx, |ws, _| ws.tabs.active());
    let close: &'static str = Box::leak(format!("tab-close-{active}").into_boxed_str());
    assert_eq!(tip_of(cx, close), ("Close Tab".to_string(), shown));

    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([
            gpui::KeyBinding::new("cmd-shift-9", crate::app::ToggleSidebar, Some("Workspace")),
            gpui::KeyBinding::new("ctrl-alt-w", crate::app::CloseTab, Some("Workspace")),
        ]);
    });
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(tip_of(cx, "toggle-sidebar"), ("Toggle sidebar".to_string(), drawn("cmd-shift-9")));
    assert_eq!(tip_of(cx, close), ("Close Tab".to_string(), drawn("ctrl-alt-w")));
    assert_eq!(tip_of(cx, "toggle-live"), ("Live voice".to_string(), None), "no key bound: the words alone");
    assert_eq!(tip_of(cx, "ed-back"), ("Back".to_string(), None));
}

/// A tooltip waits `DELAY`, kept in one place; it is half a second.
#[gpui::test]
fn a_tooltip_waits_half_a_second(cx: &mut TestAppContext) {
    assert_eq!(tooltip::DELAY, std::time::Duration::from_millis(500));
    let (_dir, _ws, _, cx) = crate::leader_keys_tests::open(cx, "sc-tip-delay");
    let at = cx.debug_bounds("toggle-sidebar").expect("the sidebar's button").center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.executor().advance_clock(tooltip::DELAY - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tooltip").is_none(), "not before it");
    cx.executor().advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tooltip").is_some(), "then it shows");
}

/// No key is typed by hand beside a title row, tab row or AI panel
/// button, or beside Undo and Redo in the ⋯ menu.
#[test]
fn the_title_row_types_no_key_by_hand() {
    let cmd = concat!("\\u{", "2318}");
    let app = include_str!("app.rs");
    assert!(!app.contains(concat!("tooltip::", "with_key(")), "src/app.rs builds no tooltip key by hand");
    let typed: Vec<&str> = app.lines().filter(|l| l.contains(cmd)).collect();
    assert!(typed.is_empty(), "src/app.rs types a key: {typed:#?}");
    assert!(!include_str!("agent_panel.rs").contains(&format!("\"Stop {cmd}.\"")), "Stop's key is read");
    assert!(include_str!("ai_panel_header.rs").contains("key_of(&crate::app::FocusAgent, cx)"), "the AI button's key comes the same way");
}

/// The action items of `menus`, submenus too.
fn menu_actions(menus: &[gpui::Menu], out: &mut Vec<(String, Box<dyn gpui::Action>)>) {
    for menu in menus {
        for item in &menu.items {
            match item {
                gpui::MenuItem::Action { name, action, .. } => out.push((name.to_string(), action.boxed_clone())),
                gpui::MenuItem::Submenu(sub) => menu_actions(std::slice::from_ref(sub), out),
                _ => {}
            }
        }
    }
}

/// A pop-up menu's row and the menu bar's item for the same action show
/// the same key: `key_of` is the key the menu bar draws (gpui's rule:
/// the first binding that works in a note, or else the first).
#[gpui::test]
fn key_of_is_the_key_the_menu_bar_draws(cx: &mut TestAppContext) {
    let _dir = bound(cx, "sc-menu-bar");
    cx.update(|cx: &mut App| {
        crate::design::text_field::init(cx);
        let mut note = gpui::KeyContext::new_with_defaults(gpui::OperatingSystem::Mac);
        for name in ["Workspace", "Pane", "Editor"] {
            note.add(name);
        }
        let mut items = Vec::new();
        menu_actions(&crate::menus(crate::Shown::default()), &mut items);
        assert!(items.len() > 20, "the menu bar's items: {}", items.len());
        let mut with_key = 0;
        for (name, action) in items {
            let menu_bar = {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let all: Vec<&gpui::KeyBinding> = keymap.bindings_for_action(action.as_ref()).collect();
                let pick = all.iter().find(|b| b.predicate().is_none_or(|p| p.eval(std::slice::from_ref(&note)))).or(all.first());
                pick.map(|b| b.keystrokes().iter().map(|k| crate::shortcuts::mac(k.inner())).collect::<Vec<_>>().join(" "))
            };
            with_key += menu_bar.is_some() as usize;
            assert_eq!(key_of(action.as_ref(), cx).map(|k| k.to_string()), menu_bar, "{name}");
        }
        assert!(with_key > 10, "items with a key: {with_key}");
    });
}

// ---- the editor's keys in one table (shortcuts-rework.md, step 7) ----

/// Every key the editor binds today, in the order bound, in a note
/// (`Editor`) and then in Vim outside Insert (`EditorVim`): copied from
/// the hand-written lines before they became a table. At equal depth
/// the binding made last wins, so the order is behaviour. A key change
/// changes this list.
const EDITOR_TODAY: &[(&str, &str, &str)] = &[
    ("cmd-z", "editor::Undo", "Editor"),
    ("cmd-shift-z", "editor::Redo", "Editor"),
    ("cmd-c", "editor::Copy", "Editor"),
    ("cmd-x", "editor::Cut", "Editor"),
    ("cmd-v", "editor::Paste", "Editor"),
    ("cmd-shift-v", "editor::PastePlain", "Editor"),
    ("cmd-f", "editor::Find", "Editor"),
    ("shift-f10", "editor::OpenContextMenu", "Editor"),
    ("cmd-l", "editor::AskAboutSelection", "Editor"),
    ("enter", "editor::Enter", "Editor"),
    ("shift-enter", "editor::ShiftEnter", "Editor"),
    ("cmd-enter", "editor::ToggleTodo", "Editor"),
    ("backspace", "editor::Backspace", "Editor"),
    ("shift-backspace", "editor::Backspace", "Editor"),
    ("ctrl-h", "editor::Backspace", "Editor"),
    ("delete", "editor::Delete", "Editor"),
    ("shift-delete", "editor::Delete", "Editor"),
    ("ctrl-d", "editor::Delete", "Editor"),
    ("alt-backspace", "editor::DeleteWordBack", "Editor"),
    ("alt-delete", "editor::DeleteWordForward", "Editor"),
    ("cmd-backspace", "editor::DeleteToLineStart", "Editor"),
    ("tab", "editor::Tab", "Editor"),
    ("shift-tab", "editor::ShiftTab", "Editor"),
    ("left", "editor::MoveLeft", "Editor"),
    ("ctrl-b", "editor::MoveLeft", "Editor"),
    ("right", "editor::MoveRight", "Editor"),
    ("ctrl-f", "editor::MoveRight", "Editor"),
    ("up", "editor::MoveUp", "Editor"),
    ("ctrl-p", "editor::MoveUp", "Editor"),
    ("down", "editor::MoveDown", "Editor"),
    ("ctrl-n", "editor::MoveDown", "Editor"),
    ("shift-left", "editor::SelectLeft", "Editor"),
    ("shift-right", "editor::SelectRight", "Editor"),
    ("shift-up", "editor::SelectUp", "Editor"),
    ("shift-down", "editor::SelectDown", "Editor"),
    ("alt-left", "editor::WordLeft", "Editor"),
    ("alt-right", "editor::WordRight", "Editor"),
    ("alt-shift-left", "editor::SelectWordLeft", "Editor"),
    ("alt-shift-right", "editor::SelectWordRight", "Editor"),
    ("cmd-left", "editor::LineStart", "Editor"),
    ("home", "editor::LineStart", "Editor"),
    ("ctrl-a", "editor::LineStart", "Editor"),
    ("cmd-right", "editor::LineEnd", "Editor"),
    ("end", "editor::LineEnd", "Editor"),
    ("ctrl-e", "editor::LineEnd", "Editor"),
    ("cmd-shift-left", "editor::SelectLineStart", "Editor"),
    ("shift-home", "editor::SelectLineStart", "Editor"),
    ("cmd-shift-right", "editor::SelectLineEnd", "Editor"),
    ("shift-end", "editor::SelectLineEnd", "Editor"),
    ("cmd-up", "editor::DocStart", "Editor"),
    ("cmd-down", "editor::DocEnd", "Editor"),
    ("cmd-shift-up", "editor::SelectToDocStart", "Editor"),
    ("cmd-shift-down", "editor::SelectToDocEnd", "Editor"),
    ("cmd-a", "editor::SelectAll", "Editor"),
    ("cmd-b", "editor::Bold", "Editor"),
    ("cmd-i", "editor::Italic", "Editor"),
    ("cmd-u", "editor::Underline", "Editor"),
    ("cmd-shift-x", "editor::Strike", "Editor"),
    ("cmd-e", "editor::InlineCode", "Editor"),
    ("cmd-alt-0", "editor::TurnText", "Editor"),
    ("cmd-alt-1", "editor::TurnH1", "Editor"),
    ("cmd-alt-2", "editor::TurnH2", "Editor"),
    ("cmd-alt-3", "editor::TurnH3", "Editor"),
    ("cmd-shift-7", "editor::TurnNumbered", "Editor"),
    ("cmd-&", "editor::TurnNumbered", "Editor"),
    ("cmd-shift-8", "editor::TurnBullet", "Editor"),
    ("cmd-*", "editor::TurnBullet", "Editor"),
    ("escape", "editor::Escape", "Editor"),
    ("alt-up", "editor::MoveBlockUp", "Editor"),
    ("alt-down", "editor::MoveBlockDown", "Editor"),
    ("ctrl-[", "editor::Escape", "Editor"),
    ("cmd-z", "editor::Undo", "EditorVim"),
    ("cmd-shift-z", "editor::Redo", "EditorVim"),
    ("cmd-c", "editor::Copy", "EditorVim"),
    ("cmd-x", "editor::Cut", "EditorVim"),
    ("cmd-v", "editor::Paste", "EditorVim"),
    ("cmd-shift-v", "editor::PastePlain", "EditorVim"),
    ("cmd-f", "editor::Find", "EditorVim"),
    ("cmd-l", "editor::AskAboutSelection", "EditorVim"),
    ("shift-f10", "editor::OpenContextMenu", "EditorVim"),
    ("cmd-enter", "editor::ToggleTodo", "EditorVim"),
    ("cmd-up", "editor::DocStart", "EditorVim"),
    ("cmd-down", "editor::DocEnd", "EditorVim"),
    ("cmd-a", "editor::SelectAll", "EditorVim"),
    ("cmd-b", "editor::Bold", "EditorVim"),
    ("cmd-i", "editor::Italic", "EditorVim"),
    ("cmd-u", "editor::Underline", "EditorVim"),
    ("cmd-shift-x", "editor::Strike", "EditorVim"),
    ("cmd-e", "editor::InlineCode", "EditorVim"),
    ("cmd-alt-0", "editor::TurnText", "EditorVim"),
    ("cmd-alt-1", "editor::TurnH1", "EditorVim"),
    ("cmd-alt-2", "editor::TurnH2", "EditorVim"),
    ("cmd-alt-3", "editor::TurnH3", "EditorVim"),
    ("cmd-shift-7", "editor::TurnNumbered", "EditorVim"),
    ("cmd-&", "editor::TurnNumbered", "EditorVim"),
    ("cmd-shift-8", "editor::TurnBullet", "EditorVim"),
    ("cmd-*", "editor::TurnBullet", "EditorVim"),
    ("escape", "editor::Escape", "EditorVim"),
    ("ctrl-[", "editor::Escape", "EditorVim"),
    ("alt-up", "editor::MoveBlockUp", "EditorVim"),
    ("alt-down", "editor::MoveBlockDown", "EditorVim"),
];

#[gpui::test]
fn the_editors_table_binds_exactly_todays_keys_in_their_order(cx: &mut TestAppContext) {
    cx.update(|cx: &mut App| crate::editor::init(cx));
    let now: Vec<String> = cx.update(|cx: &mut App| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter(|b| b.action().name().starts_with("editor::"))
            .map(|b| format!("{} {:?} {}", b.action().name(), b.keystrokes(), b.predicate().map(|p| p.to_string()).unwrap_or_default()))
            .collect()
    });
    let today: Vec<String> = EDITOR_TODAY.iter().map(|(keys, action, context)| format!("{action} {:?} {context}", gpui::KeyBinding::new(keys, NoKey, None).keystrokes())).collect();
    assert_eq!(now.len(), today.len());
    assert_eq!(now, today);
    // Both contexts are in it, the note's first.
    let vim = EDITOR_TODAY.iter().position(|(_, _, c)| *c == crate::editor::vim::CONTEXT).expect("Vim's context");
    assert!(EDITOR_TODAY[..vim].iter().all(|(_, _, c)| *c == "Editor") && EDITOR_TODAY[vim..].iter().all(|(_, _, c)| *c == crate::editor::vim::CONTEXT));
    assert_eq!((vim, EDITOR_TODAY.len() - vim), (71, 30));
}

/// The editor's lines on the Shortcuts page today, in the page's order:
/// copied from the hand-written list before it was built from the table.
const EDITOR_PAGE_TODAY: &[(&str, &[&str], &str)] = &[
    ("Undo", &["cmd-z"], "editor::Undo"),
    ("Redo", &["cmd-shift-z"], "editor::Redo"),
    ("Cut", &["cmd-x"], "editor::Cut"),
    ("Copy", &["cmd-c"], "editor::Copy"),
    ("Paste", &["cmd-v"], "editor::Paste"),
    ("Paste as plain text", &["cmd-shift-v"], "editor::PastePlain"),
    ("Select all", &["cmd-a"], "editor::SelectAll"),
    ("Find in the note", &["cmd-f"], "editor::Find"),
    ("Ask About Selection", &["cmd-l"], "editor::AskAboutSelection"),
    ("The right-click menu", &["shift-f10"], "editor::OpenContextMenu"),
    ("Bold", &["cmd-b"], "editor::Bold"),
    ("Italic", &["cmd-i"], "editor::Italic"),
    ("Underline", &["cmd-u"], "editor::Underline"),
    ("Strikethrough", &["cmd-shift-x"], "editor::Strike"),
    ("Code", &["cmd-e"], "editor::InlineCode"),
    ("Turn into text", &["cmd-alt-0"], "editor::TurnText"),
    ("Turn into heading 1", &["cmd-alt-1"], "editor::TurnH1"),
    ("Turn into heading 2", &["cmd-alt-2"], "editor::TurnH2"),
    ("Turn into heading 3", &["cmd-alt-3"], "editor::TurnH3"),
    ("Turn into a numbered list", &["cmd-shift-7", "cmd-&"], "editor::TurnNumbered"),
    ("Turn into a bullet list", &["cmd-shift-8", "cmd-*"], "editor::TurnBullet"),
    ("Tick or untick a to-do", &["cmd-enter"], "editor::ToggleTodo"),
    ("Move the block up", &["alt-up"], "editor::MoveBlockUp"),
    ("Move the block down", &["alt-down"], "editor::MoveBlockDown"),
    ("To the note's start", &["cmd-up"], "editor::DocStart"),
    ("To the note's end", &["cmd-down"], "editor::DocEnd"),
    ("Select to the note's start", &["cmd-shift-up"], "editor::SelectToDocStart"),
    ("Select to the note's end", &["cmd-shift-down"], "editor::SelectToDocEnd"),
    ("To the line's start", &["cmd-left"], "editor::LineStart"),
    ("To the line's end", &["cmd-right"], "editor::LineEnd"),
    ("Select to the line's start", &["cmd-shift-left"], "editor::SelectLineStart"),
    ("Select to the line's end", &["cmd-shift-right"], "editor::SelectLineEnd"),
    ("A word left", &["alt-left"], "editor::WordLeft"),
    ("A word right", &["alt-right"], "editor::WordRight"),
    ("Select a word left", &["alt-shift-left"], "editor::SelectWordLeft"),
    ("Select a word right", &["alt-shift-right"], "editor::SelectWordRight"),
    ("Delete a word back", &["alt-backspace"], "editor::DeleteWordBack"),
    ("Delete a word forward", &["alt-delete"], "editor::DeleteWordForward"),
    ("Delete to the line's start", &["cmd-backspace"], "editor::DeleteToLineStart"),
];

#[test]
fn the_editors_page_rows_are_exactly_todays_in_their_order() {
    let now: Vec<(&str, &[&str], &str)> = crate::editor::SHOWN_KEYS.iter().map(|s| (s.name, s.keys, s.action)).collect();
    assert_eq!(now, EDITOR_PAGE_TODAY);
    assert!(crate::editor::SHOWN_KEYS.iter().all(|s| s.group == Group::Editor && s.context == Some("Editor")));
}
