//! The Editor settings' look: text size, font and line spacing, as the
//! note's text specs take them. The agent panel's text keeps its sizes.

use super::text::{self, BodyFont, Look, Spacing, TextSize, TextSpec};
use gpui::black;

fn with(look: Look) {
    text::set_look(look);
}

#[test]
fn the_default_look_is_todays_text() {
    with(Look::default());
    let b = TextSpec::body(black());
    assert_eq!((b.size, b.line_height), (15., 24.));
    let h1 = TextSpec::heading(1, black());
    assert_eq!((h1.size, h1.line_height), (26., 32.));
    let code = TextSpec::mono(black());
    assert_eq!((code.size, code.line_height), (13., 20.));
    assert_eq!(b.font, BodyFont::System);
}

#[test]
fn text_size_sets_the_body_and_scales_headings_and_code_with_it() {
    for (size, body) in [(TextSize::Small, 14.), (TextSize::Default, 15.), (TextSize::Large, 17.), (TextSize::Larger, 19.)] {
        with(Look { size, ..Look::default() });
        let k = body / 15.;
        let b = TextSpec::body(black());
        assert_eq!(b.size, body, "{size:?}");
        assert_eq!(b.line_height, (24. * k).round(), "{size:?}");
        let h2 = TextSpec::heading(2, black());
        assert_eq!((h2.size, h2.line_height), ((21. * k).round(), (28. * k).round()), "{size:?}");
        let code = TextSpec::mono(black());
        assert_eq!(code.size, (13. * k).round(), "{size:?}");
    }
}

#[test]
fn line_spacing_changes_line_heights_only() {
    with(Look { spacing: Spacing::Compact, ..Look::default() });
    let compact = TextSpec::body(black());
    with(Look { spacing: Spacing::Relaxed, ..Look::default() });
    let relaxed = TextSpec::body(black());
    assert_eq!((compact.size, relaxed.size), (15., 15.));
    assert!(compact.line_height < 24. && relaxed.line_height > 24., "{} {}", compact.line_height, relaxed.line_height);
}

#[test]
fn the_font_goes_to_body_and_headings_but_code_stays_mono() {
    with(Look { font: BodyFont::Serif, ..Look::default() });
    assert_eq!(TextSpec::body(black()).font, BodyFont::Serif);
    assert_eq!(TextSpec::heading(1, black()).font, BodyFont::Serif);
    assert!(TextSpec::mono(black()).mono);
}

#[test]
fn the_agent_panels_text_keeps_its_sizes_and_font() {
    let panel = |look| {
        with(look);
        let b = TextSpec::body(black()).compact();
        let h = TextSpec::heading(1, black()).compact();
        (b.size, b.line_height, b.font, h.size, h.line_height)
    };
    let before = panel(Look::default());
    let after = panel(Look { size: TextSize::Larger, spacing: Spacing::Relaxed, font: BodyFont::Mono, code_wrap: true });
    assert_eq!(before, after);
}

mod applied {
    use super::super::Editor;
    use super::super::text::{Look, TextSize};
    use gpui::{AppContext, Entity, IntoElement, TestAppContext, VisualTestContext, point, px, size};
    use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

    fn note(code: Option<&str>) -> Document {
        let mut blocks: Vec<Block> = (1..=120)
            .map(|i| {
                let mut b = Block::new(BlockId(i), BlockKind::Text);
                b.text = RichText::plain(&"A line of a note that wraps once or twice at the width. ".repeat(2));
                b
            })
            .collect();
        if let Some(c) = code {
            let mut b = Block::new(BlockId(999), BlockKind::Code { lang: None });
            b.text = RichText::plain(c);
            blocks.insert(0, b);
        }
        Document { blocks, ..Document::default() }
    }

    fn draw(editor: &Entity<Editor>, cx: &mut VisualTestContext) {
        let e = editor.clone();
        cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    }

    /// The note's whole height as the list knows it, once every row has
    /// been drawn.
    fn height(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
        editor.update(cx, |ed, _| ed.list.scroll_to(gpui::ListOffset::default()));
        draw(editor, cx);
        for _ in 0..200 {
            editor.update(cx, |ed, _| ed.list.scroll_by(px(500.)));
            draw(editor, cx);
        }
        editor.read_with(cx, |ed, _| f32::from(ed.list.viewport_bounds().size.height + ed.list.max_offset_for_scrollbar().y))
    }

    #[gpui::test]
    fn a_larger_text_size_lays_the_note_out_again_at_once_on_the_same_row(cx: &mut TestAppContext) {
        super::with(Look::default());
        let cx = cx.add_empty_window();
        let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, note(None))));
        let before = height(&editor, cx);
        editor.update(cx, |ed, _| ed.list.scroll_to(gpui::ListOffset { item_ix: 60, offset_in_item: px(0.) }));
        draw(&editor, cx);
        let top = editor.read_with(cx, |ed, _| ed.list.logical_scroll_top().item_ix);
        editor.update(cx, |ed, cx| ed.set_look(Look { size: TextSize::Larger, ..Look::default() }, cx));
        draw(&editor, cx);
        assert_eq!(editor.read_with(cx, |ed, _| ed.list.logical_scroll_top().item_ix), top, "the same row stays at the top");
        let after = height(&editor, cx);
        assert!(after > before * 1.15, "laid out again: {before:.0}pt, then {after:.0}pt");
    }

    #[gpui::test]
    fn wrapping_code_makes_a_long_code_line_take_more_rows(cx: &mut TestAppContext) {
        super::with(Look::default());
        let cx = cx.add_empty_window();
        let long = "let x = some_function(with, many, arguments) + another_call(more, arguments, here) * yet_another(value, and, more);";
        let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, note(Some(long)))));
        let scrolls = height(&editor, cx);
        editor.update(cx, |ed, cx| ed.set_look(Look { code_wrap: true, ..Look::default() }, cx));
        let wraps = height(&editor, cx);
        assert!(wraps > scrolls + 10., "a sideways line {scrolls:.0}pt, wrapped {wraps:.0}pt");
    }
}
