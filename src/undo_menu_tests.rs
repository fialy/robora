//! Undo and Redo at the top of the ⋯ menu (`undo-in-menus.md`): the
//! note's own history as ⌘Z and ⇧⌘Z, greyed with nothing to do, and the
//! keys back in the note after. Made-up notes only.

use super::Workspace;
use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Pos, RichText, Sel};

const WORDS: &str = "SYNC TEST words";

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        super::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1100.), px(800.)));
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST undo", None).unwrap();
            let mut b = Block::new(BlockId(500), BlockKind::Text);
            b.text = RichText::plain(WORDS);
            sh.library.get_mut(id).unwrap().blocks = vec![b];
            crate::persistence::save_changes(&mut sh.library);
            id
        });
        ws.open(id, window, cx);
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, _| ed.core.set_sel(Sel::caret(Pos { block: BlockId(500), offset: WORDS.len() })));
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    (ws, cx)
}

fn click(cx: &mut VisualTestContext, what: &'static str) {
    let b = cx.debug_bounds(what).unwrap_or_else(|| panic!("{what} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn text(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone())
}

fn note_has_keys(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ws.read(cx).editor.read(cx).focus_handle(cx).is_focused(window))
}

/// 1. "abc" typed; ⋯ › Undo takes it back, ⋯ › Redo brings it again;
/// the keys are in the note after each.
#[gpui::test]
fn undo_and_redo_in_the_more_menu(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("undo-more-menu");
    let (ws, cx) = open(cx);
    cx.simulate_input("abc");
    assert_eq!(text(&ws, cx), format!("{WORDS}abc"));
    click(cx, "ed-opts");
    let (undo, first) = (cx.debug_bounds("opt-undo").expect("Undo"), cx.debug_bounds("opt-open-right").expect("the first item before"));
    assert!(undo.origin.y < first.origin.y, "at the top");
    click(cx, "opt-undo");
    assert_eq!(text(&ws, cx), WORDS, "as before");
    assert!(note_has_keys(&ws, cx), "the keys back in the note");
    click(cx, "ed-opts");
    click(cx, "opt-redo");
    assert_eq!(text(&ws, cx), format!("{WORDS}abc"));
    assert!(note_has_keys(&ws, cx));
}

/// 2. A fresh note, nothing typed: both greyed (a click does nothing,
/// the menu stays open).
#[gpui::test]
fn with_nothing_typed_both_are_greyed(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("undo-more-greyed");
    let (ws, cx) = open(cx);
    click(cx, "ed-opts");
    for item in ["opt-undo", "opt-redo"] {
        click(cx, item);
        assert_eq!(text(&ws, cx), WORDS);
        assert!(cx.debug_bounds(item).is_some(), "{item} greyed: the menu stays");
    }
}

/// Two panes, two notes, both typed in; the left focused. The right
/// pane's ⋯ › Undo takes back the right note's typing only: the press
/// focuses that pane first, so the menu acts on its own editor.
#[gpui::test]
fn the_right_pane_s_undo_is_the_right_note_s(cx: &mut TestAppContext) {
    let _dir = crate::persistence::held_test_dir("undo-more-two-panes");
    let (ws, cx) = open(cx);
    let left = ws.read_with(cx, |ws, _| ws.current.unwrap());
    let right = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST undo right", None).unwrap();
            let mut b = Block::new(BlockId(600), BlockKind::Text);
            b.text = RichText::plain(WORDS);
            sh.library.get_mut(id).unwrap().blocks = vec![b];
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| ws.open_to_the_right(right, window, cx));
    cx.run_until_parked();
    let right_pane = ws.read_with(cx, |ws, _| ws.panes.focused);
    let left_pane = ws.read_with(cx, |ws, _| *ws.panes.parked.keys().next().expect("the left pane parked"));
    // Typed in the right note, then in the left.
    let type_in = |ws: &Entity<Workspace>, block: BlockId, what: &str, cx: &mut VisualTestContext| {
        ws.update_in(cx, |ws, window, cx| {
            ws.editor.update(cx, |ed, _| ed.core.set_sel(Sel::caret(Pos { block, offset: WORDS.len() })));
            ws.refocus_editor(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input(what);
    };
    type_in(&ws, BlockId(600), "R", cx);
    ws.update_in(cx, |ws, window, cx| ws.focus_pane(left_pane, window, cx));
    cx.run_until_parked();
    type_in(&ws, BlockId(500), "L", cx);
    assert_eq!(ws.read_with(cx, |ws, _| (ws.current, ws.panes.focused)), (Some(left), left_pane));
    // The right pane's ⋯: the left one's, moved by the panes' offset.
    let (lp, rp) = (cx.debug_bounds(Box::leak(format!("pane-{left_pane}").into_boxed_str())).unwrap(), cx.debug_bounds(Box::leak(format!("pane-{right_pane}").into_boxed_str())).unwrap());
    // Either pane's ⋯ may be the one found: the right pane's, by the
    // panes' offset if it's the left's.
    let opts = cx.debug_bounds("ed-opts").unwrap().center();
    let at = if rp.contains(&opts) {
        opts
    } else {
        assert!(lp.contains(&opts));
        gpui::point(opts.x + (rp.origin.x - lp.origin.x), opts.y + (rp.origin.y - lp.origin.y))
    };
    assert!(rp.contains(&at), "on the right pane");
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.panes.focused), right_pane, "the press focused the right pane");
    click(cx, "opt-undo");
    let text_of = |ws: &Entity<Workspace>, id, cx: &mut VisualTestContext| {
        ws.update(cx, |ws, cx| ws.save_current(cx));
        ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks[0].text.text.clone())
    };
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[0].text.text.clone()), WORDS, "the right note is back");
    assert_eq!(text_of(&ws, right, cx), WORDS);
    assert_eq!(text_of(&ws, left, cx), format!("{WORDS}L"), "the left note is untouched");
}
