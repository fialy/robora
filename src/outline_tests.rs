//! ␣ar: the right panel shows the open note's headings (vim-leader-keys.md,
//! later rows): the same headings as the `[[` popup's `#`, followed as
//! he types and as the note changes; a click or Return goes to one.

use crate::app::Workspace;
use crate::leader_keys_tests::open;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};

fn block(id: u64, kind: BlockKind, text: &str) -> Block {
    let mut b = Block::new(BlockId(id), kind);
    b.text = RichText::plain(text);
    b
}

fn h(level: u8) -> BlockKind {
    BlockKind::Heading { level }
}

/// "SYNC TEST Outline": One (h1), text, Two (h2), text, Three (h3); open,
/// the caret on its first text block.
fn outlined(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> DocId {
    let id = ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST Outline", None).unwrap();
            sh.library.get_mut(id).unwrap().blocks = vec![
                block(1, h(1), "One"),
                block(2, BlockKind::Text, "first text"),
                block(3, h(2), " Two "),
                block(4, BlockKind::Text, "second text"),
                block(5, h(3), "Three"),
            ];
            crate::persistence::save_changes(&mut sh.library);
            id
        });
        ws.open(id, window, cx);
        ws.editor.update(cx, |ed, _| ed.core.sel = Some(learning_skills_core::Sel::caret(learning_skills_core::Pos { block: BlockId(2), offset: 0 })));
        ws.refocus_editor(window, cx);
        id
    });
    cx.run_until_parked();
    id
}

fn listed(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> crate::outline::Listed {
    ws.read_with(cx, crate::outline::listed)
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (BlockId, usize) {
    ws.read_with(cx, |ws, cx| {
        let c = ws.editor.read(cx).core.sel.unwrap().caret;
        (c.block, c.offset)
    })
}

fn three() -> Vec<(u8, String)> {
    vec![(1, "One".into()), (2, "Two".into()), (3, "Three".into())]
}

#[gpui::test]
fn space_a_r_shows_the_headings_and_again_the_notes(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "outline-toggle");
    outlined(&ws, cx);
    ws.update(cx, |ws, cx| {
        ws.subtree_open = false;
        cx.notify();
    });
    cx.simulate_keystrokes("space a r");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.subtree_open), "the right panel opens");
    assert_eq!(listed(&ws, cx), Some((three(), Some(BlockId(1)))), "its headings, the one above the caret current");
    // The `[[` popup's headings, the same rule.
    let doc_blocks = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks.clone());
    let popup: Vec<String> = crate::editor::wikilink::Outline::of(&doc_blocks).headings.into_iter().map(|h| h.1).collect();
    assert_eq!(popup, three().into_iter().map(|h| h.1).collect::<Vec<_>>());
    cx.simulate_keystrokes("space a r");
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), None, "the notes under it again");
    assert!(ws.read_with(cx, |ws, _| ws.subtree_open));
}

#[gpui::test]
fn the_outline_follows_typing_and_the_open_note(cx: &mut TestAppContext) {
    let (_dir, ws, a, cx) = open(cx, "outline-follows");
    outlined(&ws, cx);
    cx.simulate_keystrokes("space a r");
    cx.run_until_parked();
    // Read from the editor itself: the heading shows before the note is
    // saved (in the same update as the typing).
    let now = ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| {
            ed.core.doc.blocks.push(block(6, h(2), "Four"));
            ed.core.touch();
            cx.notify();
        });
        crate::outline::listed(ws, cx)
    });
    assert_eq!(now.unwrap().0.last(), Some(&(2, "Four".to_string())), "a heading typed shows");
    cx.run_until_parked();
    // Another note, with no headings: it stays on the outline, and says so.
    ws.update_in(cx, |ws, window, cx| ws.open(a, window, cx));
    cx.run_until_parked();
    assert_eq!(listed(&ws, cx), Some((vec![], None)));
    assert!(cx.debug_bounds("outline-empty").is_some(), "No headings in this note.");
}

#[gpui::test]
fn a_click_or_return_goes_to_the_heading(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "outline-go");
    outlined(&ws, cx);
    cx.simulate_keystrokes("space a r");
    cx.run_until_parked();
    let row = cx.debug_bounds("outline-row-1").expect("Two's row (rows count from 0)");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), (BlockId(3), 0), "a click: its start");
    assert_eq!(listed(&ws, cx).unwrap().1, Some(BlockId(3)), "now the current heading");
    // The panel's keys: j j Return.
    cx.simulate_keystrokes("cmd-alt-r j j j enter");
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), (BlockId(5), 0), "Return: the third heading");
    assert_eq!(ws.read_with(cx, |ws, _| ws.panel_keys), None, "and the note has the keys");
}

/// ⌘⌥R on the outline: the ring on the heading the caret is under at
/// once (else nothing shows the keys came), and j moves it on.
#[gpui::test]
fn cmd_alt_r_rings_the_current_heading_at_once(cx: &mut TestAppContext) {
    let (_dir, ws, _a, cx) = open(cx, "outline-ring");
    outlined(&ws, cx);
    cx.simulate_keystrokes("space a r");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-alt-r");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.outline_highlight), Some(BlockId(1)), "One: the caret is under it");
    let ring = cx.debug_bounds("panel-key-row").expect("the ring is drawn");
    let one = cx.debug_bounds("outline-row-0").unwrap();
    assert!(one.contains(&ring.center()), "on One's row");
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    let ring = cx.debug_bounds("panel-key-row").unwrap();
    assert!(cx.debug_bounds("outline-row-1").unwrap().contains(&ring.center()), "j: on Two's");
}
