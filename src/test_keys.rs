//! Tests press "the key of command X" (shortcuts-rework.md, step 1):
//! they name the command or the action, and the key bound to it is
//! pressed, whichever it is. A test that is about a key itself still
//! writes the key.

use gpui::VisualTestContext;

/// Presses `binding`'s keys, written back as gpui writes them.
fn press_binding(cx: &mut VisualTestContext, binding: Option<gpui::KeyBinding>, what: &str) {
    let Some(binding) = binding else { panic!("no key is bound to {what}") };
    let keys = binding.keystrokes().iter().map(|k| k.inner().unparse(gpui::OperatingSystem::Mac)).collect::<Vec<_>>().join(" ");
    cx.simulate_keystrokes(&keys);
    cx.run_until_parked();
}

/// Presses the first key bound to `action`.
pub(crate) fn press(cx: &mut VisualTestContext, action: &dyn gpui::Action) {
    let binding = cx.update(|_, cx| crate::shortcuts::first_binding(action, cx));
    press_binding(cx, binding, action.name());
}

/// Presses the first key bound to the catalog command `id`.
pub(crate) fn press_command(cx: &mut VisualTestContext, id: &str) {
    let binding = cx.update(|_, cx| crate::shortcuts::binding_of_command(id, None, cx));
    press_binding(cx, binding, id);
}

/// Presses the key of "go to tab `n`" (9: the last tab).
pub(crate) fn press_tab(cx: &mut VisualTestContext, n: i64) {
    let binding = cx.update(|_, cx| crate::shortcuts::binding_of_command("tab.go", Some(n), cx));
    press_binding(cx, binding, &format!("tab.go {n}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leader_keys_tests::open;
    use gpui::TestAppContext;
    use learning_skills_core::{BlockId, Pos, Sel};

    #[gpui::test]
    fn a_commands_key_toggles_the_sidebar(cx: &mut TestAppContext) {
        let (_dir, ws, _, cx) = open(cx, "test-keys-sidebar");
        let before = ws.read_with(cx, |ws, _| ws.sidebar_open);
        press_command(cx, "panel.sidebar");
        assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), !before);
        press_command(cx, "panel.sidebar");
        assert_eq!(ws.read_with(cx, |ws, _| ws.sidebar_open), before);
    }

    #[gpui::test]
    fn an_actions_key_makes_the_selection_bold(cx: &mut TestAppContext) {
        let (_dir, ws, _, cx) = open(cx, "test-keys-bold");
        ws.update_in(cx, |ws, window, cx| {
            ws.editor.update(cx, |ed, cx| {
                ed.set_vim(false, false, cx);
                ed.core.sel = Some(Sel { anchor: Pos { block: BlockId(500), offset: 0 }, caret: Pos { block: BlockId(500), offset: 4 } });
            });
            ws.refocus_editor(window, cx);
        });
        cx.run_until_parked();
        press(cx, &crate::editor::Bold);
        let text = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.clone());
        assert!(text.all_marks(0..4, |m| m.bold), "the selection is bold");
        assert!(text.all_marks(4..9, |m| !m.bold), "and nothing else");
    }

    #[gpui::test]
    #[should_panic(expected = "no key is bound to no.such")]
    fn a_command_with_no_key_panics_with_its_id(cx: &mut TestAppContext) {
        let (_dir, _ws, _, cx) = open(cx, "test-keys-none");
        press_command(cx, "no.such");
    }

    #[gpui::test]
    fn tab_nine_goes_to_the_last_tab(cx: &mut TestAppContext) {
        let (_dir, ws, a, cx) = open(cx, "test-keys-tabs");
        ws.update_in(cx, |ws, window, cx| {
            for title in ["SYNC TEST B", "SYNC TEST C"] {
                let id = ws.shared.update(cx, |sh, _| sh.library.create_note(title, Some(a)).unwrap());
                ws.open_in_new_tab(id, true, window, cx);
            }
            ws.refocus_editor(window, cx);
        });
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| (ws.tabs.len(), ws.tabs.active())), (3, 0));
        press_tab(cx, 9);
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.active()), 2, "the last tab");
        press_tab(cx, 1);
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs.active()), 0, "the first");
    }
}
