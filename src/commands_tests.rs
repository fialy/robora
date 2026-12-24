// Not `super::*`: that brings gpui's own `test` attribute along.
use super::{By, COMMANDS, SHORTCUTS, check, for_action, key_equivalents, workspace_keys};
use crate::app::{NewDoc, ToggleSidebar, ToggleSubtree, ToggleStudy, ToggleStudySession, ToggleAgent, ToggleLive, ToggleProvider, SidebarPrev, SidebarNext, SidebarFold, SidebarUnfold, OpenSearch, NavBack, NavForward, NewTab, CloseTab, ReopenClosedTab, NextTab, PreviousTab, GoToTab1, GoToTab2, GoToTab3, GoToTab4, GoToTab5, GoToTab6, GoToTab7, GoToTab8, GoToLastTab, CloseWindow, NewWindow};
use gpui::{Action, KeyBinding};

/// Every key the workspace binds today, in the order bound: a menu and
/// a tooltip show a command's first key (⌃Tab before ⌘⇧]). A key change
/// changes this list.
const TODAY: &[(&str, &str)] = &[
    ("cmd-n", "workspace::NewDoc"),
    ("cmd-shift-l", "workspace::ToggleSidebar"),
    ("cmd-shift-r", "workspace::ToggleSubtree"),
    ("cmd-\\", "workspace::ToggleStudy"),
    ("cmd-shift-s", "workspace::ToggleStudySession"),
    ("cmd-j", "workspace::FocusAgent"),
    ("cmd-shift-i", "workspace::ToggleLive"),
    ("cmd-k", "workspace::OpenSearch"),
    // Back and forward through the notes opened, as the arrows do.
    ("cmd-[", "workspace::NavBack"),
    ("cmd-]", "workspace::NavForward"),
    ("cmd-t", "workspace::NewTab"),
    ("cmd-w", "workspace::CloseTab"),
    ("cmd-shift-t", "workspace::ReopenClosedTab"),
    ("ctrl-tab", "workspace::NextTab"),
    ("cmd-shift-]", "workspace::NextTab"),
    ("ctrl-shift-tab", "workspace::PreviousTab"),
    ("cmd-shift-[", "workspace::PreviousTab"),
    ("cmd-1", "workspace::GoToTab1"),
    ("cmd-2", "workspace::GoToTab2"),
    ("cmd-3", "workspace::GoToTab3"),
    ("cmd-4", "workspace::GoToTab4"),
    ("cmd-5", "workspace::GoToTab5"),
    ("cmd-6", "workspace::GoToTab6"),
    ("cmd-7", "workspace::GoToTab7"),
    ("cmd-8", "workspace::GoToTab8"),
    ("cmd-9", "workspace::GoToLastTab"),
    ("cmd-shift-w", "workspace::CloseWindow"),
    ("cmd-shift-n", "workspace::NewWindow"),
    ("cmd-.", "workspace::StopAi"),
    ("alt-space", "workspace::PushToTalk"),
    ("cmd-0", "workspace::FocusEditor"),
    ("cmd-alt-l", "workspace::FocusSidebar"),
    ("cmd-alt-r", "workspace::FocusRightPanel"),
    ("cmd-alt-t", "workspace::FocusTabs"),
    // Through the note tree (tree-moves.md): ⌥⌘ arrows first (the keys
    // shown), the older ⌃⌘ arrows still work. The walk through the
    // sidebar's rows has no keys of its own.
    ("cmd-alt-up", "workspace::TreeParent"),
    ("ctrl-cmd-up", "workspace::TreeParent"),
    ("cmd-alt-down", "workspace::TreeChild"),
    ("ctrl-cmd-down", "workspace::TreeChild"),
    ("cmd-alt-left", "workspace::TreePrevious"),
    ("ctrl-cmd-left", "workspace::TreePrevious"),
    ("cmd-alt-right", "workspace::TreeNext"),
    ("ctrl-cmd-right", "workspace::TreeNext"),
    ("ctrl-cmd-r", "recording::ToggleRecording"),
    ("escape", "workspace::StopAiOnEscape"),
    // The key that was Back says where Back went (`moved_keys`).
    ("cmd-o", "workspace::BackKeyMoved"),
];

fn shown(b: &KeyBinding) -> String {
    format!("{} {:?}", b.action().name(), b.keystrokes())
}

/// A shortcut on a symbol key (⌘[ ⌘] ⌘\\ ⌘⇧[ ⌘⇧] ⌘.) is loaded with
/// Apple's key equivalents, so on a layout that needs ⌥ for it (German,
/// French, Spanish, …) it moves where macOS's own menus put it (⌘ö, ⌘^);
/// a letter, a digit or a named key never moves.
#[test]
fn symbol_shortcuts_are_loaded_with_key_equivalents() {
    for k in ["cmd-[", "cmd-]", "cmd-\\", "cmd-shift-[", "cmd-shift-]", "cmd-."] {
        assert!(key_equivalents(k), "{k}");
    }
    for k in ["cmd-n", "cmd-1", "cmd-alt-up", "ctrl-tab", "alt-space", "cmd-shift-s", "escape"] {
        assert!(!key_equivalents(k), "{k}");
    }
    // Every symbol key in the table.
    let symbols: Vec<&str> = SHORTCUTS.iter().flat_map(|s| s.keys.iter().copied()).filter(|k| key_equivalents(k)).collect();
    assert_eq!(symbols, ["cmd-\\", "cmd-[", "cmd-]", "cmd-shift-]", "cmd-shift-[", "cmd-."]);
}

#[gpui::test]
fn the_table_binds_exactly_todays_keys_in_their_order(cx: &mut gpui::TestAppContext) {
    let now: Vec<String> = cx.update(|cx| workspace_keys(cx)).iter().map(shown).collect();
    let today: Vec<String> = TODAY
        .iter()
        .map(|(keys, action)| format!("{action} {:?}", KeyBinding::new(keys, NewDoc, Some("Workspace")).keystrokes()))
        .collect();
    assert_eq!(now, today);
}

#[test]
fn every_workspace_action_runs_a_command_in_the_table() {
    let mut actions: Vec<Box<dyn Action>> = Vec::new();
    actions.push(Box::new(NewDoc));
    actions.push(Box::new(ToggleSidebar));
    actions.push(Box::new(ToggleSubtree));
    actions.push(Box::new(ToggleStudy));
    actions.push(Box::new(ToggleStudySession));
    actions.push(Box::new(ToggleAgent));
    actions.push(Box::new(ToggleLive));
    actions.push(Box::new(ToggleProvider));
    actions.push(Box::new(SidebarPrev));
    actions.push(Box::new(SidebarNext));
    actions.push(Box::new(SidebarFold));
    actions.push(Box::new(SidebarUnfold));
    actions.push(Box::new(OpenSearch));
    actions.push(Box::new(NavBack));
    actions.push(Box::new(NavForward));
    actions.push(Box::new(NewTab));
    actions.push(Box::new(CloseTab));
    actions.push(Box::new(ReopenClosedTab));
    actions.push(Box::new(NextTab));
    actions.push(Box::new(PreviousTab));
    actions.push(Box::new(GoToTab1));
    actions.push(Box::new(GoToTab2));
    actions.push(Box::new(GoToTab3));
    actions.push(Box::new(GoToTab4));
    actions.push(Box::new(GoToTab5));
    actions.push(Box::new(GoToTab6));
    actions.push(Box::new(GoToTab7));
    actions.push(Box::new(GoToTab8));
    actions.push(Box::new(GoToLastTab));
    actions.push(Box::new(CloseWindow));
    actions.push(Box::new(NewWindow));
    actions.push(Box::new(crate::app::FindPacks));
    actions.push(Box::new(crate::editor::vim::ToggleVim));
    actions.push(Box::new(crate::settings_overlay::OpenSettings));
    actions.push(Box::new(crate::About));
    actions.push(Box::new(crate::settings_overlay::OpenShortcuts));
    actions.push(Box::new(crate::SendFeedback));
    actions.push(Box::new(crate::app::UndoAiAction));
    actions.push(Box::new(crate::app::TreeParent));
    actions.push(Box::new(crate::app::TreeChild));
    actions.push(Box::new(crate::app::TreeNext));
    actions.push(Box::new(crate::app::TreePrevious));
    actions.push(Box::new(crate::app::StopAi));
    actions.push(Box::new(crate::app::NewChat));
    actions.push(Box::new(crate::app::ChatHistory));
    actions.push(Box::new(crate::app::QuizOutLoud));
    actions.push(Box::new(crate::app::PushToTalk));
    actions.push(Box::new(crate::app::FocusEditor));
    actions.push(Box::new(crate::app::FocusAgent));
    actions.push(Box::new(crate::app::FocusSidebar));
    actions.push(Box::new(crate::app::FocusRightPanel));
    actions.push(Box::new(crate::app::FocusTabs));
    actions.push(Box::new(crate::app::SearchTitles));
    actions.push(Box::new(crate::app::SwitchTabPicker));
    actions.push(Box::new(crate::app::CloseTabKeepWindow));
    actions.push(Box::new(crate::app::ToggleOutline));
    actions.push(Box::new(crate::app::SearchWord));
    actions.push(Box::new(crate::app::SearchRecent));
    actions.push(Box::new(crate::app::RevealOpenNote));
    actions.push(Box::new(crate::app::OpenToTheRight));
    actions.push(Box::new(crate::app::AskAboutNote));
    actions.push(Box::new(crate::app::MoveNoteTo));
    actions.push(Box::new(crate::app::DeleteNote));
    actions.push(Box::new(crate::recording::ToggleRecording));
    actions.push(Box::new(crate::trash_panel::OpenDeletedNotes));
    for a in &actions {
        let (id, args) = for_action(a.as_ref()).unwrap_or_else(|| panic!("{} runs no command", a.name()));
        assert!(check(id, &args, By::User).is_ok(), "{} → {id} {args}", a.name());
    }
    assert_eq!(for_action(&GoToTab3), Some(("tab.go", serde_json::json!({ "n": 3 }))));
    assert_eq!(for_action(&GoToLastTab), Some(("tab.go", serde_json::json!({ "n": 9 }))));
    // Every command is reachable by some action, and ids are unique; but
    // the ones that need a note, blocks or Markdown, which no key gives
    // (the AI's).
    for c in COMMANDS {
        assert_eq!(COMMANDS.iter().filter(|d| d.id == c.id).count(), 1, "{} twice", c.id);
        if c.args.iter().any(|a| !a.optional && !matches!(a.kind, crate::app::commands::Kind::Int { .. })) {
            continue;
        }
        assert!(actions.iter().any(|a| for_action(a.as_ref()).is_some_and(|(id, _)| id == c.id)), "{} has no action", c.id);
    }
}

#[test]
fn run_command_refuses_unknown_ids_bad_arguments_and_user_only_commands() {
    use serde_json::json;
    assert!(check("no.such", &json!({}), By::User).is_err());
    for id in ["window.close", "window.new", "app.settings", "ai.provider", "live.toggle", "editor.vim", "app.feedback"] {
        assert!(check(id, &json!({}), By::User).is_ok(), "{id} for the user");
        let e = check(id, &json!({}), By::Ai).unwrap_err();
        assert!(e.contains("user only"), "{id}: {e}");
    }
    assert!(check("tab.next", &json!({}), By::Ai).is_ok());
    assert!(check("tab.next", &serde_json::Value::Null, By::Ai).is_ok());
    assert!(check("tab.go", &json!({ "n": 2 }), By::Ai).is_ok());
    for bad in [json!({}), json!({ "n": 0 }), json!({ "n": 10 }), json!({ "n": "2" }), json!({ "n": 2.5 }), json!({ "n": 2, "x": 1 }), json!([2])] {
        assert!(check("tab.go", &bad, By::Ai).is_err(), "{bad}");
    }
    assert!(check("tab.next", &json!({ "n": 1 }), By::User).is_err(), "no arguments it doesn't take");
}
