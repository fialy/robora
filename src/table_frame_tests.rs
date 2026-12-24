//! A wide table's scroll frame ends at the note's column, not under the
//! right panel or past the window (table-scrollbar.md, 4).

use crate::app::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, RichText, Table, TableCell};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    (ws, cx)
}

#[gpui::test]
fn a_wide_tables_frame_ends_at_the_notes_column(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("table-frame");
    let (ws, cx) = open(cx);
    cx.simulate_resize(size(px(900.), px(600.)));
    ws.update_in(cx, |ws, window, cx| {
        if !ws.subtree_open {
            ws.toggle_subtree(window, cx);
        }
        ws.editor.update(cx, |ed, cx| {
            let mut t = Table::empty(2, 4);
            t.widths = Some(vec![300.; 4]);
            for (i, c) in t.rows.iter_mut().flatten().enumerate() {
                *c = TableCell { text: RichText::plain(format!("SYNC TEST {i}")), id: BlockId(910 + i as u64) };
            }
            ed.core.doc.blocks = vec![Block::new(BlockId(900), BlockKind::Table(t))];
            ed.core.touch();
            cx.notify();
        });
    });
    cx.run_until_parked();
    let frame = cx.debug_bounds("table-scroll-900").expect("the table is drawn");
    let row = cx.debug_bounds("editor-row-1").expect("its row");
    let right = cx.debug_bounds("right-column").expect("the right panel is open");
    let column = row.right() - px(32.);
    assert!(frame.right() <= column + px(0.5), "the frame {frame:?} ends inside the note's column (right edge {column:?})");
    assert!(frame.right() <= right.left(), "not under the right panel {right:?}");
}

/// A pasted table of 1,000 and of 2,000 rows: every row reaches the
/// library, and how long the paste and a redraw take. Prints timings; run
/// with `cargo test --bin learning-skills-app -- --ignored --nocapture
/// a_pasted_table_of_thousands_of_rows` (add `--release` for the numbers
/// that count). Reference, 2026-12-23, the paste timed until all is still,
/// after a table's spelling was drawn once per gathering, not per batch
/// (big-table-paste.md): release, 1,000 rows paste 0.89 s, redraw 32 ms, a
/// key 38 ms; 2,000 rows paste 1.2 s, redraw 66 ms, a key 81 ms. Debug,
/// 2,000 rows: 3.8 s (19.9 s before it, 70 s before the queue fix).
#[gpui::test]
#[ignore]
fn a_pasted_table_of_thousands_of_rows(cx: &mut TestAppContext) {
    use gpui::{ClipboardItem, Focusable};
    use learning_skills_core::editor::{Pos, Sel};
    use std::time::Instant;
    let rows_in = |blocks: &[Block]| -> usize {
        blocks.iter().map(|b| if let BlockKind::Table(t) = &b.kind { t.rows.len() } else { 0 }).sum()
    };
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("table-paste");
    let (ws, cx) = open(cx);
    for rows in [1000, 2000] {
        let mut clip = String::from("| item | amount | note |\n|---|---|---|\n");
        for i in 0..rows {
            clip.push_str(&format!("| row {i} | {} | made-up note {rows}-{i} |\n", i * 7));
        }
        ws.update_in(cx, |ws, window, cx| {
            let h = ws.editor.focus_handle(cx);
            window.focus(&h, cx);
            ws.editor.update(cx, |ed, cx| {
                ed.core.doc.blocks = vec![Block::new(BlockId(800), BlockKind::Text)];
                ed.core.sel = Some(Sel::caret(Pos { block: BlockId(800), offset: 0 }));
                ed.core.touch();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.write_to_clipboard(ClipboardItem::new_string(clip));
        let t = Instant::now();
        cx.simulate_keystrokes("cmd-v");
        cx.run_until_parked();
        let paste = t.elapsed().as_millis();
        let t = Instant::now();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let redraw = t.elapsed().as_millis();
        let t = Instant::now();
        cx.simulate_keystrokes("x");
        cx.run_until_parked();
        let key = t.elapsed().as_millis();
        println!("{rows} rows: paste {paste} ms, redraw {redraw} ms, a key typed {key} ms");
        let shown = ws.read_with(cx, |ws, cx| rows_in(&ws.editor.read(cx).core.doc.blocks));
        assert_eq!(shown, rows + 1, "every row and the heading in the note");
        ws.update(cx, |ws, cx| ws.save_current(cx));
        ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| crate::persistence::save_changes(&mut sh.library)));
        let cur = ws.read_with(cx, |ws, _| ws.current.unwrap());
        let lib = crate::persistence::load().expect("the test library reads back");
        assert_eq!(rows_in(&lib.get(cur).expect("the note").blocks), rows + 1, "every row read back");
    }
}
