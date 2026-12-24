//! Start or Stop Recording (the owner, on 1019: "adding a shortcut for
//! recording"): ⌃⌘R starts a recording in the open note at the caret, as
//! "/" › Audio recording does, and stops the one that runs; in the note
//! and in the right panel, not in a field elsewhere. The recorder is the
//! tests' stand-in, never the microphone.

use crate::app::Workspace;
use crate::recording::tests::{B, guard, note, open};
use gpui::{Entity, Focusable, VisualTestContext};
use learning_skills_core::{BlockId, BlockKind, Pos, Sel};

fn running(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<BlockId> {
    ws.read_with(cx, |ws, cx| ws.recording_in(ws.current, cx))
}

fn kinds(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(BlockId, bool)> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().map(|b| (b.id, matches!(b.kind, BlockKind::Audio { .. }))).collect())
}

/// The caret in `block`, the note with the keys.
fn caret_in(ws: &Entity<Workspace>, block: BlockId, cx: &mut VisualTestContext) {
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block, offset: 0 }))));
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
}

fn press(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("ctrl-cmd-r");
    cx.run_until_parked();
}

/// In an empty paragraph: it becomes the recording; ⌃⌘R again stops it.
#[gpui::test]
fn the_key_starts_a_recording_at_the_caret_and_stops_it(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-toggle");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key", cx);
    caret_in(&ws, B, cx);
    press(cx);
    assert_eq!(running(&ws, cx), Some(B), "the empty paragraph is the recording");
    press(cx);
    assert_eq!(running(&ws, cx), None, "stopped");
    let kept = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.iter().find(|b| b.id == B).map(|b| b.kind.clone()));
    assert!(matches!(kept, Some(BlockKind::Audio { ref src, .. }) if !src.is_empty()), "a recording kept: {kept:?}");
}

/// In a paragraph with text: the recording goes in after it.
#[gpui::test]
fn after_text_the_recording_goes_in_below(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-after");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key after", cx);
    caret_in(&ws, BlockId(500), cx);
    press(cx);
    let k = kinds(&ws, cx);
    assert_eq!(k.len(), 3, "{k:?}");
    assert_eq!((k[0].0, k[1].1, k[2].0), (BlockId(500), true, B), "after the text, before the rest");
    assert_eq!(running(&ws, cx), Some(k[1].0));
    press(cx);
    assert_eq!(running(&ws, cx), None);
}

/// With the keys in the right panel: the open note gets it.
#[gpui::test]
fn it_works_from_the_right_panel(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-right");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key panel", cx);
    caret_in(&ws, B, cx);
    ws.update_in(cx, |ws, window, cx| ws.give_panel_keys(crate::app::PanelKeys::Subtree, window, cx));
    cx.run_until_parked();
    press(cx);
    assert_eq!(running(&ws, cx), Some(B));
    press(cx);
    assert_eq!(running(&ws, cx), None);
}

/// In a field elsewhere (Settings' search): nothing.
#[gpui::test]
fn a_field_elsewhere_gets_nothing(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-field");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key field", cx);
    caret_in(&ws, B, cx);
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Shortcuts), window, cx));
    cx.run_until_parked();
    let field = ws.read_with(cx, |ws, _| crate::settings_overlay::SettingsHost::settings(ws).shortcuts_field.clone());
    cx.update(|window, cx| {
        let f = field.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    let before = kinds(&ws, cx);
    press(cx);
    assert_eq!(running(&ws, cx), None);
    assert_eq!(kinds(&ws, cx), before, "the note as it was");
}

/// A running recording stops from anywhere: with the keys in a field
/// (Settings' search), ⌃⌘R stops it.
#[gpui::test]
fn it_stops_from_a_field_too(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-stop-field");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key stop", cx);
    caret_in(&ws, B, cx);
    press(cx);
    assert_eq!(running(&ws, cx), Some(B));
    ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Shortcuts), window, cx));
    cx.run_until_parked();
    let field = ws.read_with(cx, |ws, _| crate::settings_overlay::SettingsHost::settings(ws).shortcuts_field.clone());
    cx.update(|window, cx| {
        let f = field.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    press(cx);
    assert_eq!(ws.read_with(cx, |ws, cx| ws.sh(cx).recording.is_some()), false, "stopped from the field");
}

/// On the Shortcuts page and in the Edit menu, with ⌃⌘R.
#[gpui::test]
fn it_is_listed_with_its_key(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-listed");
    let (_ws, cx) = open(cx);
    cx.update(|_, cx| crate::app_menu(cx));
    let rows = cx.update(|_, cx| crate::shortcuts::rows(cx));
    let row = rows.iter().find(|r| r.name == "Start or stop recording").expect("on the page");
    assert_eq!(row.keys, ["\u{2303}\u{2318}R"]);
    assert_eq!(row.group, crate::shortcuts::Group::Editor);
    let menu = cx.update(|_, cx| cx.key_bindings().borrow().bindings_for_action(&crate::recording::ToggleRecording).map(|b| b.keystrokes()[0].inner().unparse(gpui::OperatingSystem::Mac)).collect::<Vec<_>>());
    assert_eq!(menu, ["ctrl-cmd-r"]);
}

/// With the caret in a child block (inside a callout): the recording
/// goes in after that top-level block, not at the note's end.
#[gpui::test]
fn in_a_child_block_it_goes_after_its_top_block(cx: &mut gpui::TestAppContext) {
    let _g = guard("key-child");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST record key child", cx);
    let child = BlockId(777);
    ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, _| {
            let mut c = learning_skills_core::Block::new(child, BlockKind::Text);
            c.text = learning_skills_core::RichText::plain("inside");
            ed.core.doc.blocks[0].kind = BlockKind::Callout;
            ed.core.doc.blocks[0].children.push(c);
        })
    });
    caret_in(&ws, child, cx);
    press(cx);
    let k = kinds(&ws, cx);
    assert_eq!(k.len(), 3, "{k:?}");
    assert!(k[1].1, "right after the callout: {k:?}");
    assert_eq!(k[2].0, B, "the rest after it");
    press(cx);
    assert_eq!(running(&ws, cx), None);
}
