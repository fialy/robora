//! The note's scrollbar: rows not drawn yet count with an estimated
//! height, so the note's length (and the thumb) is about right from the
//! first frame, instead of growing as rows are drawn.

use super::Editor;
use gpui::{AppContext, Entity, IntoElement, TestAppContext, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

/// 300 paragraphs of a few lines each.
fn long_note() -> Document {
    let blocks = (1..=300)
        .map(|i| {
            let mut b = Block::new(BlockId(i), BlockKind::Text);
            b.text = RichText::plain(&"A sentence of a long note, wrapping over lines. ".repeat(1 + (i as usize % 4)));
            b
        })
        .collect();
    Document { blocks, ..Document::default() }
}

/// The note's whole height as the list knows it now.
fn content(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    editor.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height + ed.list.max_offset_for_scrollbar().y))
}

#[gpui::test]
fn the_notes_length_is_about_right_before_its_rows_are_drawn(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, long_note())));
    let draw = |cx: &mut VisualTestContext| {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    };
    draw(cx);
    let first = content(&editor, cx);
    // Scroll to the end, drawing on the way, so every row gets measured.
    for _ in 0..400 {
        editor.update(cx, |ed, _| ed.list.scroll_by(px(400.)));
        draw(cx);
    }
    let last = content(&editor, cx);
    let off = (first - last).abs() / last;
    assert!(off < 0.25, "known at first {first:.0}pt, at the end {last:.0}pt ({:.0}% off)", off * 100.);
}

/// Paragraphs of a line or two, with a long code block every tenth block
/// and a short one every seventh (the owner's code notes).
fn code_note() -> Document {
    let blocks = (1..=200)
        .map(|i| {
            let kind = match i {
                i if i % 10 == 0 => BlockKind::Code { lang: Some("rust".into()) },
                i if i % 7 == 0 => BlockKind::Code { lang: None },
                _ => BlockKind::Text,
            };
            let mut b = Block::new(BlockId(i), kind.clone());
            b.text = RichText::plain(&match kind {
                BlockKind::Code { lang: Some(_) } => "let x = 1;\n".repeat(30),
                BlockKind::Code { .. } => "a = 1\n".repeat(3),
                _ => "A sentence of a note. ".repeat(1 + (i as usize % 2)),
            });
            b
        })
        .collect();
    Document { blocks, ..Document::default() }
}

/// Before any row is drawn, the rows above row `k` count with their own
/// blocks' hints, not an average: a long code block is counted long.
#[gpui::test]
fn each_row_counts_with_its_own_blocks_hint(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let doc = code_note();
    let blocks = doc.blocks.clone();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc)));
    let common = f32::from(super::common_hint(&blocks, super::READING_W));
    for k in [1usize, 10, 11, 50, 101, 200] {
        let above = editor.update(cx, |ed, _| {
            ed.list.scroll_to(gpui::ListOffset { item_ix: k, offset_in_item: px(0.) });
            -f32::from(ed.list.scroll_px_offset_for_scrollbar().y)
        });
        // Row 0 is the title; row j + 1 is block j.
        let want = common + blocks[..k - 1].iter().map(|b| super::row_hint_of(b, super::READING_W)).sum::<f32>();
        assert_eq!(above, want, "above row {k}");
    }
}

/// The most one frame's drawing may change a code note's length.
const JUMP: f32 = 200.;

/// Scrolling a code note through, no frame changes the note's length by
/// much: a code block drawn was already counted near its own height.
#[gpui::test]
fn a_code_notes_length_holds_steady_while_it_scrolls(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, code_note())));
    let draw = |cx: &mut VisualTestContext| {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    };
    draw(cx);
    let mut seen = vec![content(&editor, cx)];
    for _ in 0..300 {
        editor.update(cx, |ed, _| ed.list.scroll_by(px(200.)));
        draw(cx);
        seen.push(content(&editor, cx));
    }
    // The thumb jumps when one frame's drawing changes the length a lot.
    let jump = seen.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
    let last = *seen.last().unwrap();
    eprintln!("code note: first {:.0}, last {last:.0}, biggest jump {jump:.0}pt", seen[0]);
    assert!(jump < JUMP, "one frame changed the note's length by {jump:.0}pt");
}

/// A note with three backlinks: its end row (the backlinks) counts with
/// about its own height before it's drawn, so reaching the end of the note
/// doesn't make it longer in one step (+93 pt in the bench, with one).
#[gpui::test]
fn the_end_row_counts_with_its_own_height(cx: &mut TestAppContext) {
    for links in [1, 3, 8] {
        end_row_counted_and_drawn(cx, links);
    }
}

fn end_row_counted_and_drawn(cx: &mut TestAppContext, links: u64) {
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, long_note())));
    editor.update(cx, |ed, _| {
        ed.backlinks = (1..=links)
            .map(|i| learning_skills_core::links::Backlink {
                doc: learning_skills_core::DocId(i),
                title: format!("A note that links here {i}"),
                block: BlockId(i),
                line: "The line that links to this note, shortened.".into(),
            })
            .collect()
    });
    let draw = |cx: &mut VisualTestContext| {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    };
    draw(cx);
    // What the list counts the end row as, before it's drawn: the whole
    // length less everything above it.
    let n = editor.read_with(cx, |ed, _| ed.list.item_count());
    let total = content(&editor, cx);
    let above = editor.update(cx, |ed, _| {
        ed.list.scroll_to(gpui::ListOffset { item_ix: n - 1, offset_in_item: px(0.) });
        -f32::from(ed.list.scroll_px_offset_for_scrollbar().y)
    });
    let counted = total - above;
    draw(cx);
    let drawn = f32::from(cx.debug_bounds("editor-end-row").expect("the end row is drawn").size.height);
    assert!(drawn > 100., "backlinks are a tall row ({drawn})");
    assert!((counted - drawn).abs() <= 24., "{links} backlinks: the end row counted as {counted:.0}pt, drawn {drawn:.0}pt");
}
