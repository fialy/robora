//! Vim's ⌃E and ⌃Y: a line at a time, the cursor where it is until it
//! would leave the window.

use super::Editor;
use gpui::{AppContext, Context, Entity, Focusable, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, px, size};
use learning_skills_core::editor::vim::VimKey;
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};

struct Root(Entity<Editor>);
impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// `n` paragraphs, of one to four lines, in Vim's Normal mode, the cursor
/// in block `at`.
fn open(n: u64, at: u64, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    let blocks: Vec<Block> = (1..=n)
        .map(|i| {
            let mut b = Block::new(BlockId(i), BlockKind::Text);
            b.text = RichText::plain(&"A sentence of a long note, wrapping over lines. ".repeat(1 + 3 * (i as usize % 4)));
            b
        })
        .collect();
    open_blocks(blocks, at, cx)
}

fn open_blocks(blocks: Vec<Block>, at: u64, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    let doc = Document { blocks, ..Document::default() };
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::editor::vim::init(cx);
    });
    let (root, cx) = cx.add_window_view(|_, cx| Root(cx.new(|cx| Editor::with_doc(cx, doc))));
    cx.simulate_resize(size(px(700.), px(600.)));
    let ed = root.read_with(cx, |r, _| r.0.clone());
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(at), offset: 5 }));
        let f = ed.focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    (ed, cx)
}

fn keys(k: &str, times: usize, cx: &mut VisualTestContext) {
    for _ in 0..times {
        cx.simulate_keystrokes(k);
        cx.run_until_parked();
    }
}

/// How far the note is scrolled.
fn scrolled(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| -f32::from(ed.list.scroll_px_offset_for_scrollbar().y))
}

fn at(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Pos {
    ed.read_with(cx, |ed, _| ed.core.sel.unwrap().caret)
}

/// Whether the cursor's whole row is on screen, and its x.
fn seen(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (bool, f32) {
    ed.read_with(cx, |ed, _| {
        let v = ed.list.viewport_bounds();
        let p = ed.core.sel.unwrap().caret;
        let cache = ed.text_cache.borrow();
        let Some(l) = cache.get(&p.block) else { return (false, 0.) };
        let c = l.caret_position(p.offset, false);
        (c.y >= v.top() - px(0.5) && c.y + l.line_height <= v.bottom() + px(0.5), c.x.into())
    })
}

#[gpui::test]
fn a_line_at_a_time_and_the_cursor_stays(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    let (from, was) = (scrolled(&ed, cx), at(&ed, cx));
    keys("ctrl-e", 1, cx);
    let line = scrolled(&ed, cx) - from;
    assert!((20. ..=30.).contains(&line), "{line}");
    keys("ctrl-e", 1, cx);
    assert!((scrolled(&ed, cx) - from - 2. * line).abs() < 0.5);
    assert_eq!(at(&ed, cx), was, "the cursor is where it was");
    keys("ctrl-y", 2, cx);
    assert!((scrolled(&ed, cx) - from).abs() < 0.5);
    assert_eq!(at(&ed, cx), was);
    // With a count.
    cx.simulate_keystrokes("3");
    keys("ctrl-e", 1, cx);
    assert!((scrolled(&ed, cx) - from - 3. * line).abs() < 0.5);
}

/// It goes with the text only at the window's edge, a row at a time, and
/// keeps its column.
#[gpui::test]
fn at_the_edge_the_cursor_moves_to_stay_in_view(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    let (_, x) = seen(&ed, cx);
    for (key, down) in [("ctrl-e", true), ("ctrl-y", false)] {
        let (first, mut last) = (at(&ed, cx), at(&ed, cx));
        for n in 0..60 {
            keys(key, 1, cx);
            let (all, now_x) = seen(&ed, cx);
            assert!(all, "{key} {n}: in view");
            assert!((now_x - x).abs() < 12., "{key} {n}: its column, {now_x} for {x}");
            let p = at(&ed, cx);
            let on = |p: Pos| (p.block.0, p.offset);
            assert!(if down { on(p) >= on(last) } else { on(p) <= on(last) }, "{key} {n}: never back");
            assert!(p.block.0.abs_diff(last.block.0) <= 1, "{key} {n}: no leap");
            last = p;
        }
        assert_ne!(last, first, "{key}");
    }
}

/// At the note's start and end nothing scrolls, and the cursor stays.
#[gpui::test]
fn at_the_notes_ends_it_stays(cx: &mut TestAppContext) {
    let (ed, cx) = open(12, 2, cx);
    let was = at(&ed, cx);
    keys("ctrl-y", 5, cx);
    assert_eq!((scrolled(&ed, cx), at(&ed, cx)), (0., was));
    keys("ctrl-e", 80, cx);
    let (end, p) = (scrolled(&ed, cx), at(&ed, cx));
    assert!(end > 0. && seen(&ed, cx).0);
    keys("ctrl-e", 5, cx);
    assert_eq!((scrolled(&ed, cx), at(&ed, cx)), (end, p));
}

/// In Visual the selection goes along, as in Vim.
#[gpui::test]
fn in_visual_the_selection_grows(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    keys("v", 1, cx);
    keys("ctrl-e", 40, cx);
    let sel = ed.read_with(cx, |ed, _| ed.core.sel.unwrap());
    assert_eq!(sel.anchor.block, BlockId(5));
    assert!(sel.caret.block.0 > 5, "{sel:?}");
}

/// In Insert, and with Vim off, ⌃E stays macOS's: the line's end.
#[gpui::test]
fn outside_vims_commands_ctrl_e_is_the_lines_end(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 4, cx);
    let from = scrolled(&ed, cx);
    ed.update_in(cx, |ed, window, cx| ed.run_vim(VimKey::ch('i'), window, cx));
    cx.run_until_parked();
    keys("ctrl-e", 1, cx);
    assert_eq!(scrolled(&ed, cx), from);
    assert!(at(&ed, cx).offset > 5);
}

/// Headings, lists, code, tables, pictures and lines, and how many blocks.
fn every_kind(cx: &mut TestAppContext) -> (Entity<Editor>, usize, &mut VisualTestContext) {
    let part = "# A heading\n\nSome text\n\n- one\n- two\n\n```\na\nb\n```\n\n| a | b |\n|---|---|\n| c | d |\n\n![](SYNC-TEST-missing.png)\n\n---\n\n";
    let mut blocks = learning_skills_core::format::markdown::from_markdown(&part.repeat(8));
    let n = blocks.len();
    for (i, b) in blocks.iter_mut().enumerate() {
        b.id = BlockId(i as u64 + 1);
    }
    let (ed, cx) = open_blocks(blocks, 1, cx);
    (ed, n, cx)
}

/// Past headings, a list, code, a table and a picture: always somewhere in
/// view, down to the end and back up to the start.
#[gpui::test]
fn past_every_kind_of_block(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-scroll");
    let (ed, n, cx) = every_kind(cx);
    let shown = |cx: &mut VisualTestContext| {
        ed.read_with(cx, |ed, _| ed.vim_cursor_box().is_some_and(|b| super::vim::in_view(b, ed.list.viewport_bounds())))
    };
    let mut seen = std::collections::HashSet::new();
    for key in ["ctrl-e", "ctrl-y"] {
        for i in 0..200 {
            keys(key, 1, cx);
            assert!(shown(cx), "{key} {i}: at {:?}", at(&ed, cx));
            seen.insert(at(&ed, cx).block);
        }
    }
    assert_eq!(scrolled(&ed, cx), 0., "back at the start");
    assert!(seen.len() > n / 2, "{} of {n}", seen.len());
}

/// In Visual too, past a table (its cells have no Visual): the selection
/// only grows, from where it began.
#[gpui::test]
fn in_visual_past_a_table(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-scroll-visual");
    let (ed, _, cx) = every_kind(cx);
    keys("v", 1, cx);
    let mut last = 0;
    for i in 0..60 {
        keys("ctrl-e", 1, cx);
        let (sel, block) = ed.read_with(cx, |ed, _| {
            let s = ed.core.sel.unwrap();
            (s, ed.core.doc.blocks.iter().position(|b| b.id == s.caret.block))
        });
        assert_eq!(sel.anchor.block, BlockId(1), "{i}");
        let block = block.unwrap_or_else(|| panic!("{i}: {sel:?}"));
        assert!(block >= last, "{i}: {block} after {last}");
        last = block;
    }
    assert!(last > 8, "past the first table: {last}");
}

/// Its column is remembered over short rows, and after `$` it stays on the
/// rows' ends: on a character of the row it's in, not the next one's first.
#[gpui::test]
fn the_column_outlives_a_short_row(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    ed.update(cx, |ed, _| ed.core.sel = Some(Sel::caret(Pos { block: BlockId(5), offset: 60 })));
    cx.run_until_parked();
    let (_, x) = seen(&ed, cx);
    let (mut short, mut back) = (false, false);
    for _ in 0..60 {
        keys("ctrl-e", 1, cx);
        let now = seen(&ed, cx).1;
        short |= now < x - 40.;
        back |= short && (now - x).abs() < 12.;
    }
    assert!(short && back, "short {short}, back {back}");
    keys("$", 1, cx);
    let from = scrolled(&ed, cx);
    for i in 0..40 {
        keys("ctrl-e", 1, cx);
        assert!(seen(&ed, cx).0, "{i}");
        let left = ed.read_with(cx, |ed, _| {
            let p = ed.core.sel.unwrap().caret;
            let cache = ed.text_cache.borrow();
            let l = &cache[&p.block];
            l.rows[l.row_for_caret(p.offset, false).unwrap()].range.end - p.offset
        });
        assert!((1..=2).contains(&left), "{i}: on the row's last word, {left} before its end");
    }
    assert!(scrolled(&ed, cx) > from);
}

/// A line of text has to be wholly in view; of a picture taller than the
/// window a line's worth is enough, or the cursor could never be on it.
#[test]
fn what_counts_as_in_view() {
    use gpui::{Bounds, point};
    let view = Bounds::new(point(px(0.), px(100.)), size(px(500.), px(400.)));
    let row = |y: f32, h: f32| super::vim::in_view(Bounds::new(point(px(0.), px(y)), size(px(2.), px(h))), view);
    assert!(row(100., 24.) && row(476., 24.));
    assert!(!row(90., 24.) && !row(480., 24.) && !row(20., 24.));
    assert!(row(50., 900.) && row(-500., 640.) && !row(-500., 610.));
}

/// Two paragraphs, a table of 80 rows, two paragraphs; the cursor in the
/// table's row 4, second column.
fn long_table(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    let rows: String = (0..79).map(|i| format!("| row {i} | second {i} |\n")).collect();
    let md = format!("one\n\ntwo\n\n| a | b |\n|---|---|\n{rows}\nthree\n\nfour\n");
    let mut blocks = learning_skills_core::format::markdown::from_markdown(&md);
    for (i, b) in blocks.iter_mut().enumerate() {
        b.id = BlockId(i as u64 + 1);
    }
    let (ed, cx) = open_blocks(blocks, 1, cx);
    ed.update(cx, |ed, cx| {
        ed.core.caret_into(2, 4, 1);
        cx.notify();
    });
    cx.run_until_parked();
    (ed, cx)
}

/// The cursor's row and column in the table; its box's top in the window.
fn cell(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (Option<(usize, usize)>, f32) {
    ed.read_with(cx, |ed, _| {
        let c = ed.core.cell_at(ed.core.sel.unwrap().caret.block).map(|c| (c.row, c.col));
        (c, ed.vim_cursor_box().map_or(-1., |b| f32::from(b.top() - ed.list.viewport_bounds().top())))
    })
}

/// ⌃D and ⌃U in a long table: half a window, the cursor as many rows, in
/// its column; past the table to the note's end, and back to its start.
#[gpui::test]
fn half_a_page_in_a_long_table(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-half");
    let (ed, cx) = long_table(cx);
    let half = ed.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height)) / 2.;
    let from = scrolled(&ed, cx);
    keys("ctrl-d", 1, cx);
    assert!((scrolled(&ed, cx) - from - half).abs() < 45., "{} for {half}", scrolled(&ed, cx) - from);
    let (c, _) = cell(&ed, cx);
    assert!(c.is_some_and(|(r, col)| (8..=20).contains(&r) && col == 1), "{c:?}");
    keys("ctrl-u", 1, cx);
    let (c, _) = cell(&ed, cx);
    assert!(c.is_some_and(|(r, col)| (2..=6).contains(&r) && col == 1), "back: {c:?}");
    for (key, end) in [("ctrl-d", 5), ("ctrl-u", 1)] {
        let mut last = scrolled(&ed, cx);
        for i in 0..20 {
            keys(key, 1, cx);
            let now = scrolled(&ed, cx);
            assert!((now - last).abs() <= half + 45., "{key} {i}: no leap, {last} to {now}");
            assert!(cell(&ed, cx).1 >= 0., "{key} {i}: in view");
            last = now;
        }
        assert_eq!(at(&ed, cx).block, BlockId(end), "{key}: the note's end");
    }
}

/// `zt` `zz` `zb` put the cell's row at the top, in the middle, at the
/// bottom.
#[gpui::test]
fn z_keys_place_a_cells_row(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-z");
    let (ed, cx) = long_table(cx);
    keys("ctrl-d", 2, cx);
    let (was, _) = cell(&ed, cx);
    let h = ed.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height));
    for (k, y) in [("t", 0.), ("z", h / 2. - 12.), ("b", h - 24.)] {
        keys("z", 1, cx);
        // The first key brings the cursor off the edge: the frame after.
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        keys(k, 1, cx);
        let (c, top) = cell(&ed, cx);
        assert_eq!(c, was, "z{k}");
        assert!((top - y).abs() < 6., "z{k}: {top} for {y}");
    }
}

/// ⌃D in Visual, past a table: the selection only grows.
#[gpui::test]
fn half_a_page_in_visual_past_a_table(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-half-visual");
    let (ed, _, cx) = every_kind(cx);
    keys("v", 1, cx);
    let mut last = 0;
    for i in 0..12 {
        keys("ctrl-d", 1, cx);
        let (sel, block) = ed.read_with(cx, |ed, _| {
            let s = ed.core.sel.unwrap();
            (s, ed.core.doc.blocks.iter().position(|b| b.id == s.caret.block))
        });
        assert_eq!(sel.anchor.block, BlockId(1), "{i}");
        let block = block.unwrap_or_else(|| panic!("{i}: {sel:?}"));
        assert!(block >= last, "{i}: {block} after {last}");
        last = block;
    }
    assert!(last > 16, "past two tables: {last}");
}

/// Half a page in plain text: the cursor stays about where it is on the
/// screen, at the top edge too, where a row may be cut off.
#[gpui::test]
fn half_a_page_leaves_the_cursor_where_it_was_on_screen(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    let draw = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    for up in [0, 6, 14] {
        for i in 0..8 {
            keys("z", 1, cx);
            draw(cx);
            keys("t", 1, cx);
            keys("ctrl-y", up, cx);
            draw(cx);
            // Rolled a little, so another row is cut off by the edge.
            ed.update(cx, |ed, cx| {
                ed.list.scroll_by(px(-3. * i as f32));
                cx.notify();
            });
            draw(cx);
            let (from, (_, y)) = (scrolled(&ed, cx), cell(&ed, cx));
            keys("ctrl-d", 1, cx);
            let (_, now) = cell(&ed, cx);
            assert!(now >= 0. && (now - y).abs() < 45., "{up} {i}: at {now}, was {y}");
            draw(cx);
            assert!((scrolled(&ed, cx) - from - 300.).abs() < 45., "{up} {i}: {from} to {}", scrolled(&ed, cx));
        }
    }
}

/// Keys that come faster than the frames (held down in a note that draws
/// slowly) end where the same keys do with a frame after each.
#[gpui::test]
fn two_half_pages_before_a_frame_count_as_two(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 5, cx);
    let run = |pairs: &[char], each: bool, cx: &mut VisualTestContext| {
        ed.update(cx, |ed, cx| {
            ed.core.sel = Some(Sel::caret(Pos { block: BlockId(20), offset: 5 }));
            ed.target_x = None;
            ed.list.scroll_to(gpui::ListOffset { item_ix: 18, offset_in_item: px(0.) });
            cx.notify();
        });
        cx.run_until_parked();
        if each {
            for c in pairs {
                ed.update_in(cx, |ed, window, cx| ed.run_vim(VimKey::ctrl(*c), window, cx));
                cx.run_until_parked();
            }
        } else {
            ed.update_in(cx, |ed, window, cx| {
                for c in pairs {
                    ed.run_vim(VimKey::ctrl(*c), window, cx);
                }
            });
        }
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        (at(&ed, cx), cell(&ed, cx).1, scrolled(&ed, cx))
    };
    for pairs in [&['d', 'd'][..], &['d', 'd', 'd'], &['d', 'u'], &['u', 'd', 'd'], &['e', 'd'], &['d', 'e'], &['d', 'y', 'e'], &['d'; 8]] {
        let (one, all) = (run(pairs, true, cx), run(pairs, false, cx));
        assert!((one.1 - all.1).abs() < 45. && (one.2 - all.2).abs() < 45., "{pairs:?}: with frames {one:?}, without {all:?}");
    }
}

// ---- scrolloff: Vim's keys keep 10 lines around the cursor ----

/// Lines from the cursor's row to the window's top and bottom.
fn lines_to_edges(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (f32, f32) {
    // A frame after the last scroll, so the rows are where they're drawn.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| {
        let v = ed.list.viewport_bounds();
        let p = ed.core.sel.unwrap().caret;
        let cache = ed.text_cache.borrow();
        let l = cache.get(&p.block).expect("the cursor's block laid out");
        let c = l.caret_position(p.offset, false);
        let lh = f32::from(l.line_height);
        (f32::from(c.y - v.top()) / lh, f32::from(v.bottom() - (c.y + l.line_height)) / lh)
    })
}

#[gpui::test]
fn j_and_k_keep_ten_lines_around_the_cursor(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 1, cx);
    keys("j", 80, cx);
    assert!(scrolled(&ed, cx) > 0.);
    let (_, below) = lines_to_edges(&ed, cx);
    assert!(below >= super::VIM_SCROLLOFF_LINES as f32 - 0.6, "below the cursor: {below} lines");
    keys("k", 30, cx);
    let (above, _) = lines_to_edges(&ed, cx);
    assert!(scrolled(&ed, cx) > 0.);
    assert!(above >= super::VIM_SCROLLOFF_LINES as f32 - 0.6, "above the cursor: {above} lines");
}

/// In a window too small for 10 lines each side, the cursor stays in the
/// middle part, still in view, and `j` still goes down.
#[gpui::test]
fn in_a_small_window_the_margin_is_half_of_it(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 1, cx);
    cx.simulate_resize(size(px(700.), px(220.)));
    cx.run_until_parked();
    let first = at(&ed, cx);
    keys("j", 40, cx);
    assert_ne!(at(&ed, cx), first);
    assert!(seen(&ed, cx).0, "in view");
    let (above, below) = lines_to_edges(&ed, cx);
    assert!(above > 0. && below > 0., "{above} {below}");
}

/// Without Vim, ↓ keeps the caret's own small margin.
#[gpui::test]
fn without_vim_the_caret_margin_stays_small(cx: &mut TestAppContext) {
    let (ed, cx) = open(100, 1, cx);
    ed.update(cx, |ed, cx| ed.set_vim(false, false, cx));
    cx.run_until_parked();
    keys("down", 80, cx);
    assert!(scrolled(&ed, cx) > 0.);
    let (_, below) = lines_to_edges(&ed, cx);
    assert!(below < 5., "below the caret: {below} lines");
}

/// ⌃F and ⌃B (his ask on 988): a whole window down and up, less two lines
/// as in Vim, the cursor kept in view, from a table cell too; the half
/// page's code with a full page.
#[gpui::test]
fn a_full_page_with_ctrl_f_and_ctrl_b(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("vim-full");
    let (ed, cx) = long_table(cx);
    let page = ed.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height)) - 2. * crate::editor::text::TextSpec::body(crate::design::color::page_text()).line_height;
    let from = scrolled(&ed, cx);
    assert!(cell(&ed, cx).0.is_some(), "it starts in a cell");
    keys("ctrl-f", 1, cx);
    let by = scrolled(&ed, cx) - from;
    assert!((by - page).abs() < 45., "ctrl-f: {by} for {page}");
    assert!(cell(&ed, cx).1 >= 0., "in view");
    keys("ctrl-b", 1, cx);
    assert!((scrolled(&ed, cx) - from).abs() < 45., "ctrl-b: back, {} from {from}", scrolled(&ed, cx));
    assert!(cell(&ed, cx).1 >= 0., "in view");
}
