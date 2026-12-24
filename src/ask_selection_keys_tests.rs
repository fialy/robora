//! Ask About Selection from the keys he uses (his reports on build 884):
//! ⌘L and ␣zp with a Vim Visual selection (v, V) or a plain one put
//! exactly that text on the AI panel's chip, never the whole note.

use crate::app::Workspace;
use crate::leader_keys_tests::open;
use gpui::{Entity, VisualTestContext};
use learning_skills_core::{BlockId, Pos, Sel};

/// What the AI panel was last given: the selected text, or None for the
/// whole note.
fn asked(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Option<String>> {
    // ⌘L's ask is taken up as the next frame draws.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| ws.asking_about.last().map(|a| a.part.clone()))
}

fn clear(ws: &Entity<Workspace>, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| {
        ws.asking_about.clear();
        ws.refocus_editor(window, cx);
        ws.editor.update(cx, |ed, cx| {
            ed.set_vim(true, false, cx);
            ed.core.sel = Some(Sel::caret(Pos { block: BlockId(500), offset: 0 }));
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_l_and_space_z_p_ask_about_a_visual_selection(cx: &mut gpui::TestAppContext) {
    // The note's one line is "SYNC TEST".
    let (_dir, ws, _a, cx) = open(cx, "ask-selection-keys");
    for keys in ["cmd-l", "space z p"] {
        for (select, want) in [("v l l l", "SYNC"), ("shift-v", "SYNC TEST")] {
            clear(&ws, cx);
            cx.simulate_keystrokes(select);
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            assert_eq!(asked(&ws, cx), Some(Some(want.to_string())), "{select}, then {keys}");
            assert!(!ws.read_with(cx, |ws, cx| ws.editor.read(cx).vim.is_visual()), "{select}, then {keys}: back to Normal");
        }
    }
}

#[gpui::test]
fn cmd_l_and_space_z_p_ask_about_a_plain_selection_and_z_p_alone_the_note(cx: &mut gpui::TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "ask-selection-plain");
    for keys in ["cmd-l", "space z p"] {
        clear(&ws, cx);
        // As a mouse drag leaves it.
        ws.update(cx, |ws, cx| {
            ws.editor.update(cx, |ed, _| {
                ed.core.sel = Some(Sel { anchor: Pos { block: BlockId(500), offset: 5 }, caret: Pos { block: BlockId(500), offset: 9 } });
            })
        });
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert_eq!(asked(&ws, cx), Some(Some("TEST".to_string())), "a plain selection, then {keys}");
    }
    clear(&ws, cx);
    cx.simulate_keystrokes("space z p");
    cx.run_until_parked();
    assert_eq!(asked(&ws, cx), Some(None), "nothing selected: the whole note");
}

fn keys_in_note(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    ws.update_in(cx, |ws, window, cx| ws.editor.read(cx).focus.is_focused(window))
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Pos> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret))
}

/// His report on 932: ⌘L put the keys in the AI's field, and he might
/// want to add more. The keys stay in the note, the caret where it was,
/// Normal again; with the panel closed it opens; each send adds a chip.
#[gpui::test]
fn sending_to_the_ai_leaves_the_keys_in_the_note(cx: &mut gpui::TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "ask-keys-stay");
    for keys in ["cmd-l", "space z p"] {
        clear(&ws, cx);
        ws.update(cx, |ws, _| ws.agent_open = false);
        cx.simulate_keystrokes("v l l l");
        cx.run_until_parked();
        // Vim's cursor (on the last character), not the selection's end.
        let was = ws.read_with(cx, |ws, cx| { let ed = ws.editor.read(cx); ed.vim.cursor(&ed.core) });
        cx.simulate_keystrokes(keys);
        assert_eq!(asked(&ws, cx), Some(Some("SYNC".to_string())), "{keys}");
        assert!(ws.read_with(cx, |ws, _| ws.agent_open), "{keys}: the panel opens");
        assert!(keys_in_note(&ws, cx), "{keys}: the keys stay in the note");
        assert!(!ws.read_with(cx, |ws, cx| ws.editor.read(cx).vim.is_visual()), "{keys}: Normal");
        assert_eq!(caret(&ws, cx), was, "{keys}: the caret where it was");
        // Another selection: a second chip, the first kept.
        cx.simulate_keystrokes("w v l l l");
        cx.simulate_keystrokes(keys);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let parts: Vec<Option<String>> = ws.read_with(cx, |ws, _| ws.asking_about.iter().map(|a| a.part.clone()).collect());
        assert_eq!(parts, [Some("SYNC".to_string()), Some("TEST".to_string())], "{keys}: added, not replaced");
        assert!(keys_in_note(&ws, cx), "{keys}: still in the note");
    }
    // Ask About This Note (the menus, the command, a tab dropped on the
    // panel all come here).
    clear(&ws, cx);
    ws.update(cx, |ws, _| ws.agent_open = false);
    let was = caret(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.ask_about(a, window, cx));
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.asking_about.len()), 1, "the note's chip");
    assert!(ws.read_with(cx, |ws, _| ws.agent_open), "the panel opens");
    assert!(keys_in_note(&ws, cx), "the note: the keys stay");
    assert_eq!(caret(&ws, cx), was);
}

/// The chip that just came is lit for a moment; with Reduce Motion or
/// fades off it simply appears.
#[gpui::test]
fn the_new_chip_is_lit_unless_motion_is_reduced(cx: &mut gpui::TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "ask-chip-lit");
    clear(&ws, cx);
    cx.simulate_keystrokes("v l l l cmd-l");
    asked(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.about_lit.map(|l| l.0)), Some(0), "the new chip, lit");
    cx.simulate_keystrokes("w v l l l cmd-l");
    asked(&ws, cx);
    assert_eq!(ws.read_with(cx, |ws, _| ws.about_lit.map(|l| l.0)), Some(1), "the next one");
    crate::design::motion::set_fades(false);
    clear(&ws, cx);
    ws.update_in(cx, |ws, window, cx| ws.ask_about(a, window, cx));
    cx.run_until_parked();
    let lit = ws.read_with(cx, |ws, _| ws.about_lit);
    crate::design::motion::set_fades(true);
    assert_eq!(lit, None, "fades off: not lit");
}
