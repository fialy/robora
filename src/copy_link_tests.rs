//! "Copy Link to Note" (right-click-menus.md): the sidebar's and the right
//! panel's rows, a backlink and a crumb. The clipboard holds `[[Title]]`,
//! or `[[slug]]` when another note has that title, and pasted into a note
//! it links to that exact note.

use crate::app::Workspace;
use gpui::{ClipboardItem, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, RichText};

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

fn press(cx: &mut VisualTestContext, at: Point<Pixels>, button: MouseButton) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, button, Modifiers::none());
    cx.simulate_mouse_up(at, button, Modifiers::none());
    cx.run_until_parked();
}

fn sel(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Right-click `on`, then its menu's `item`: what the clipboard holds.
fn copy(on: &'static str, item: &'static str, cx: &mut VisualTestContext) -> String {
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    let at = cx.debug_bounds(on).unwrap_or_else(|| panic!("{on} is drawn")).center();
    press(cx, at, MouseButton::Right);
    let at = cx.debug_bounds(item).unwrap_or_else(|| panic!("{item} is drawn")).center();
    press(cx, at, MouseButton::Left);
    cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
}

fn note(ws: &Entity<Workspace>, title: &str, parent: Option<DocId>, cx: &mut VisualTestContext) -> DocId {
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.create_note(title, parent).unwrap()))
}

/// `text` pasted into the empty note `host`: the note its link reaches,
/// with the note's title shown.
fn pasted(ws: &Entity<Workspace>, host: DocId, text: &str, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            s.library.get_mut(host).unwrap().blocks = vec![Block::new(BlockId(1), BlockKind::Text)];
            s.library.mark_dirty(host);
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.open(host, window, cx);
        let f = ws.editor.read(cx).focus.clone();
        window.focus(&f, cx);
        // A caret, as when he clicks into the note to paste.
        ws.editor.update(cx, |ed, _| {
            let b = ed.core.doc.blocks[0].id;
            ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block: b, offset: 0 }));
        });
    });
    cx.run_until_parked();
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        let b = ed.core.doc.blocks.iter().find(|b| b.text.runs.iter().any(|r| r.marks.link.is_some()))?;
        let url = b.text.runs.iter().find_map(|r| r.marks.link.clone())?;
        let link = learning_skills_core::links::NoteLink::from_url(&url)?;
        let id = ws.lib(cx).id_for_slug(&link.note)?;
        let title = learning_skills_core::links::shown_title(&ws.lib(cx).get(id)?.title.text);
        (b.text.text == title).then_some(id)
    })
}

#[gpui::test]
fn a_sidebar_row_copies_its_title_and_a_shared_title_its_slug(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("copy-link-row");
    let (ws, cx) = open(cx);
    let one = note(&ws, "SYNC TEST one", None, cx);
    let twin_a = note(&ws, "SYNC TEST twin", None, cx);
    let twin_b = note(&ws, "SYNC TEST twin", None, cx);
    ws.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let row = |id: DocId| sel(format!("row-title-{}", id.0));
    assert_eq!(copy(row(one), "row-menu-copy-link", cx), "[[SYNC TEST one]]");
    for twin in [twin_a, twin_b] {
        let slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(twin).unwrap().to_string());
        assert_eq!(copy(row(twin), "row-menu-copy-link", cx), format!("[[{slug}]]"), "a shared title: its slug");
    }
    // Pasted into a note, each links to that exact note.
    let link = copy(row(twin_b), "row-menu-copy-link", cx);
    let host = note(&ws, "SYNC TEST host", None, cx);
    assert_eq!(pasted(&ws, host, &link, cx), Some(twin_b));
    let host = note(&ws, "SYNC TEST host 2", None, cx);
    assert_eq!(pasted(&ws, host, "[[SYNC TEST one]]", cx), Some(one));
}

#[gpui::test]
fn the_right_panel_a_backlink_and_a_crumb_copy_it_too(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("copy-link-panel");
    let (ws, cx) = open(cx);
    let parent = note(&ws, "SYNC TEST parent", None, cx);
    let child = note(&ws, "SYNC TEST child", Some(parent), cx);
    let linker = note(&ws, "SYNC TEST linker", None, cx);
    ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let mut b = Block::new(BlockId(9001), BlockKind::Text);
            b.text = RichText::plain("See [[SYNC TEST parent]].");
            let mut after = Block::new(BlockId(9002), BlockKind::Text);
            after.text = RichText::plain("Below it.");
            s.library.get_mut(linker).unwrap().blocks = vec![b, after];
            s.library.mark_dirty(linker);
            crate::persistence::save_changes(&mut s.library);
        })
    });
    // The right panel open on the parent, the sidebar shut: the child's row.
    ws.update_in(cx, |ws, window, cx| {
        ws.open(parent, window, cx);
        ws.sidebar_open = false;
        ws.subtree_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(copy(sel(format!("row-title-{}", child.0)), "row-menu-copy-link", cx), "[[SYNC TEST child]]");
    assert_eq!(copy("backlink-0", "backlink-menu-copy-link", cx), "[[SYNC TEST linker]]");
    // The crumbs, on the child.
    ws.update_in(cx, |ws, window, cx| ws.open(child, window, cx));
    cx.run_until_parked();
    assert_eq!(copy(sel(format!("crumb-{}", parent.0)), "crumb-menu-copy-link", cx), "[[SYNC TEST parent]]");
    assert!(ws.read_with(cx, |ws, _| ws.row_menu.is_none()), "the menu closed");
}
