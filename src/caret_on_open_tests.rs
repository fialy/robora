//! Where the caret lands when a note opens (`keys-stay-and-caret-on-open.md`
//! part 2): from ⌘K on the matched line; otherwise where it was when the
//! note was last open in this session; otherwise the start of the first
//! block. Never the end. On made-up notes only.

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Pos, RichText, Sel};

const FIRST: BlockId = BlockId(10);
const ZEBRA: BlockId = BlockId(77);
const LAST: BlockId = BlockId(99);

fn block(id: u64, text: &str) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain(text);
    b
}

/// Long enough that its end is far off screen: a first line, filler, the
/// zebra line in the middle, more filler, and a last line.
fn target_blocks() -> Vec<Block> {
    let mut v = vec![block(10, "The first line of the target.")];
    v.extend((0..40).map(|i| block(100 + i, &format!("Filler {i}."))));
    v.push(block(77, "Here a zebra walks by."));
    v.extend((0..40).map(|i| block(200 + i, &format!("More filler {i}."))));
    v.push(block(99, "The last line, at the very end."));
    v
}

struct Notes {
    source: DocId,
    target: DocId,
    walrus: DocId,
}

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, Entity<Workspace>, Notes, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    let notes = ws.update_in(cx, |ws, window, cx| {
        let notes = ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let source = lib.create_note("SYNC TEST source", None).unwrap();
            lib.get_mut(source).unwrap().blocks = vec![block(500, "Where we start.")];
            let target = lib.create_note("SYNC TEST target", None).unwrap();
            lib.get_mut(target).unwrap().blocks = target_blocks();
            let walrus = lib.create_note("SYNC TEST walrus", None).unwrap();
            let mut w = target_blocks();
            w[41] = block(77, "Nothing striped here.");
            lib.get_mut(walrus).unwrap().blocks = w;
            crate::persistence::save_changes(lib);
            Notes { source, target, walrus }
        });
        ws.open(notes.source, window, cx);
        notes
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.refocus_editor(window, cx));
    cx.run_until_parked();
    (dir, ws, notes, cx)
}

fn current(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.current)
}

fn caret(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Pos> {
    ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret))
}

fn at_start() -> Option<Pos> {
    Some(Pos { block: FIRST, offset: 0 })
}

fn search(ws: &Entity<Workspace>, query: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| ws.open_search(window, cx));
    cx.run_until_parked();
    let keys: Vec<String> = query.chars().map(|c| if c == ' ' { "space".to_string() } else { c.to_string() }).collect();
    cx.simulate_keystrokes(&keys.join(" "));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

/// His report on 932: ⌘K, Return, and the caret was at the note's end.
#[gpui::test]
fn from_the_search_the_caret_is_on_the_matched_line(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-search-line");
    search(&ws, "zebra", cx);
    assert_eq!(current(&ws, cx), Some(notes.target), "the note with the zebra");
    assert_eq!(caret(&ws, cx), Some(Pos { block: ZEBRA, offset: 7 }), "at the matched word");
    let shown = ws.read_with(cx, |ws, cx| ws.editor.read(cx).laid_out(ZEBRA));
    assert!(shown, "and scrolled to it");
}

#[gpui::test]
fn from_the_search_by_its_title_the_caret_is_at_the_start(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-search-title");
    search(&ws, "walrus", cx);
    assert_eq!(current(&ws, cx), Some(notes.walrus));
    assert_eq!(caret(&ws, cx), at_start(), "only the title matched: the first block's start");
    let top = ws.read_with(cx, |ws, cx| ws.editor.read(cx).list.logical_scroll_top().item_ix);
    assert_eq!(top, 0, "the note at its top");
}

/// Every other way of opening a note not opened before: the start, never
/// the end.
#[gpui::test]
fn every_way_of_opening_a_new_note_starts_at_its_start(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-every-way");
    // The sidebar, a link and the Go-to keys all come through `open`.
    ws.update_in(cx, |ws, window, cx| ws.open(notes.target, window, cx));
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), at_start(), "opened (sidebar, link, Go to)");
    assert_ne!(caret(&ws, cx).map(|p| p.block), Some(LAST), "never the end");
    // A new tab.
    ws.update_in(cx, |ws, window, cx| ws.open_in_new_tab(notes.walrus, false, window, cx));
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(notes.walrus));
    assert_eq!(caret(&ws, cx), at_start(), "a new tab");
    // Back: the source, where it was (its one block, never opened with a
    // caret in this test, so its start).
    ws.update_in(cx, |ws, window, cx| {
        ws.switch_tab(0, window, cx);
        ws.nav_back(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(notes.source), "back");
    assert_eq!(caret(&ws, cx), Some(Pos { block: BlockId(500), offset: 0 }), "back: its start");
}

/// Opened again in the session: back where the caret was, by every way
/// (the sidebar, back, a tab, the search by its title).
#[gpui::test]
fn opened_again_the_caret_is_where_it_was(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-again");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.target, window, cx));
    cx.run_until_parked();
    let was = Pos { block: BlockId(120), offset: 3 };
    ws.update_in(cx, |ws, window, cx| {
        ws.editor.update(cx, |ed, cx| ed.caret_to(was, cx));
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.open(notes.target, window, cx));
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), Some(was), "the sidebar: where it was");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| ws.nav_back(window, cx));
    cx.run_until_parked();
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(caret(&ws, cx), Some(was), "back: where it was");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    search(&ws, "SYNC TEST target", cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    assert_eq!(caret(&ws, cx), Some(was), "the search by its title: where it was");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    search(&ws, "target zebra", cx);
    assert_eq!(caret(&ws, cx), Some(Pos { block: ZEBRA, offset: 7 }), "a word only the body has: its line, over the place");
}

/// A place with only a scroll (the note was read, never clicked into):
/// the caret at the start of the row at the top, not off screen.
#[gpui::test]
fn a_place_with_only_a_scroll_puts_the_caret_at_the_top_row(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-scrolled");
    ws.update_in(cx, |ws, window, cx| ws.open(notes.target, window, cx));
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, _| ed.restore_place(crate::session::Place { caret: None, scroll: Some((BlockId(130), 0.)) })));
    cx.run_until_parked();
    assert_eq!(caret(&ws, cx), Some(Pos { block: BlockId(130), offset: 0 }));
}

/// In Vim, a note opened from Visual is in Normal.
#[gpui::test]
fn in_vim_a_note_opens_in_normal(cx: &mut TestAppContext) {
    let (_dir, ws, notes, cx) = open(cx, "caret-open-vim");
    ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(500), offset: 0 }));
    }));
    cx.run_until_parked();
    cx.simulate_keystrokes("v l l");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).vim.is_visual()));
    search(&ws, "zebra", cx);
    assert_eq!(current(&ws, cx), Some(notes.target));
    let normal = ws.read_with(cx, |ws, cx| ws.editor.read(cx).vim.mode == learning_skills_core::editor::vim::Mode::Normal);
    assert!(normal, "Normal");
    assert_eq!(caret(&ws, cx), Some(Pos { block: ZEBRA, offset: 7 }));
}
