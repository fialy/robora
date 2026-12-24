//! The note's reading width: text and pictures keep to `READING_W`,
//! centred, on a wide window; a narrow one uses its whole width as before.

use super::{Editor, READING_W};
use gpui::{AppContext, Entity, IntoElement, TestAppContext, VisualTestContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const SIDES: f32 = 32.;
const PARA: BlockId = BlockId(1);
const AFTER: BlockId = BlockId(3);

fn note() -> Document {
    let mut p = Block::new(PARA, BlockKind::Text);
    p.text = RichText::plain(&"A long paragraph that runs on and on, well past any line. ".repeat(40));
    let pic = Block::new(BlockId(2), BlockKind::Image { src: "sync-test-missing.png".into(), alt: None, width: None });
    let mut after = Block::new(AFTER, BlockKind::Text);
    after.text = RichText::plain("The line after the picture.");
    Document { blocks: vec![p, pic, after], ..Document::default() }
}

/// The editor drawn in a window `w` wide.
fn draw(cx: &mut TestAppContext, w: f32) -> (Entity<Editor>, &mut VisualTestContext) {
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, note())));
    let e = editor.clone();
    cx.draw(point(px(0.), px(0.)), size(px(w), px(900.)), move |_, _| e.clone().into_any_element());
    (editor, cx)
}

/// The paragraph's text box: (left, width).
fn text_box(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (f32, f32) {
    editor.read_with(cx, |ed, _| {
        let cache = ed.text_cache.borrow();
        let b = cache.get(&PARA).expect("the paragraph was laid out").bounds;
        (f32::from(b.left()), f32::from(b.size.width))
    })
}

#[gpui::test]
fn on_a_wide_window_the_text_keeps_to_the_reading_width_and_is_centred(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-1");
    let (editor, cx) = draw(cx, 1600.);
    let (left, width) = text_box(&editor, cx);
    assert!(width <= READING_W, "the text is {width}pt wide");
    assert!(width > READING_W - 2. * SIDES - 1., "and uses the reading width ({width}pt)");
    let mid = left + width / 2.;
    assert!((mid - 800.).abs() < 2., "centred in the panel: its middle is at {mid}");
}

#[gpui::test]
fn on_a_narrow_window_the_text_uses_the_whole_width_minus_the_sides(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-2");
    let w = 600.;
    let (editor, cx) = draw(cx, w);
    let (left, width) = text_box(&editor, cx);
    assert!((left - SIDES).abs() < 1., "32pt on the left: {left}");
    assert!((width - (w - 2. * SIDES)).abs() < 1., "the whole width minus the sides: {width}");
}

#[gpui::test]
fn a_picture_is_never_wider_than_the_reading_width(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-3");
    let (editor, cx) = draw(cx, 1600.);
    let column = editor.read_with(cx, |ed, _| ed.images.column.get());
    assert!(column > 0., "the picture's column was measured");
    assert!(column <= READING_W, "a picture may be {column}pt wide");
}

#[gpui::test]
fn full_width_gives_the_old_width_and_switching_back_gives_the_reading_width(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-4");
    let w = 1600.;
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, note())));
    let at = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(w), px(900.)), move |_, _| e.clone().into_any_element());
        text_box(editor, cx)
    };

    // Drawn once at the reading width, so the list has measured the rows.
    at(&editor, cx);
    editor.update(cx, |ed, cx| ed.set_full_width(true, cx));
    let (left, width) = at(&editor, cx);
    assert!((left - SIDES).abs() < 1. && (width - (w - 2. * SIDES)).abs() < 1., "full width: the whole panel minus the sides, got {left}+{width}");

    assert_no_gap(&editor, cx);

    editor.update(cx, |ed, cx| ed.set_full_width(false, cx));
    let (_, width) = at(&editor, cx);
    assert!((width - READING_W).abs() < 1., "switched back: {width}pt");
    assert_no_gap(&editor, cx);
}

/// The rows were measured again at the new width: the paragraph's text
/// ends just before the rows after it, with no overlap and no stale gap.
fn assert_no_gap(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
    editor.read_with(cx, |ed, _| {
        let cache = ed.text_cache.borrow();
        let para = cache.get(&PARA).expect("the paragraph").bounds;
        let after = cache.get(&AFTER).expect("the line after the picture").bounds;
        let between = f32::from(after.top() - para.bottom());
        // Between them: the picture's row (its failed box) and the padding.
        assert!(between > 0. && between < 200., "{between}pt between the paragraph and the next text");
    });
}

/// The paragraph's first line in a 1600pt window: (y, text left, text right).
fn first_line(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (gpui::Pixels, gpui::Pixels, gpui::Pixels) {
    editor.read_with(cx, |ed, _| {
        let b = ed.text_cache.borrow().get(&PARA).expect("laid out").bounds;
        (b.top() + px(4.), b.left(), b.right())
    })
}

fn sel(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (BlockId, usize, usize) {
    editor.read_with(cx, |ed, _| ed.core.sel.map(|s| (s.caret.block, s.anchor.offset, s.caret.offset))).expect("a caret")
}

/// A press in the empty margin left of the reading width goes to the
/// start of the line beside it.
#[gpui::test]
fn a_click_in_the_left_margin_goes_to_the_start_of_the_line(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-5");
    let (editor, cx) = draw(cx, 1600.);
    let (y, left, _) = first_line(&editor, cx);
    cx.simulate_click(point(left - px(200.), y), gpui::Modifiers::none());
    assert_eq!(sel(&editor, cx), (PARA, 0, 0));
}

/// And in the right margin, to the end of that line.
#[gpui::test]
fn a_click_in_the_right_margin_goes_to_the_end_of_the_line(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-6");
    let (editor, cx) = draw(cx, 1600.);
    let (y, _, right) = first_line(&editor, cx);
    cx.simulate_click(point(right + px(200.), y), gpui::Modifiers::none());
    let (b, _, end) = sel(&editor, cx);
    assert!(b == PARA && end > 0 && end < 200, "the end of the first line, got {b:?} {end}");
}

/// A drag that starts in the margin selects from the start of the line.
#[gpui::test]
fn a_drag_from_the_margin_selects_from_the_start_of_the_line(cx: &mut TestAppContext) {
    // A picture is looked for in the library's assets: a temporary one.
    let _dir = crate::persistence::TestDir::new("reading-width-7");
    let (editor, cx) = draw(cx, 1600.);
    let (y, left, _) = first_line(&editor, cx);
    cx.simulate_mouse_down(point(left - px(200.), y), gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(point(left + px(100.), y + px(40.)), Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    cx.run_until_parked();
    let e = editor.clone();
    cx.draw(point(px(0.), px(0.)), size(px(1600.), px(900.)), move |_, _| e.clone().into_any_element());
    cx.simulate_mouse_up(point(left + px(100.), y + px(40.)), gpui::MouseButton::Left, gpui::Modifiers::none());
    let (b, a, c) = sel(&editor, cx);
    assert!(b == PARA && a == 0 && c > 20, "dragged from the margin: {a}..{c}");
}

