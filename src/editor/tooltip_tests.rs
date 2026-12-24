//! A link's tooltip shows only in the window you're using
//! (desktop-polish-1.md #5).

use crate::editor::Editor;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

fn note() -> Document {
    let mut b = Block::new(BlockId(1), BlockKind::Text);
    b.text = RichText::plain("Read the example site for more.");
    b.text.update_marks(9..21, |m| m.link = Some("https://example.org".into()));
    Document { blocks: vec![b], ..Document::default() }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

/// The middle of the link's text, in the window.
fn over_link(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    ed.read_with(cx, |ed, _| {
        let cache = ed.text_cache.borrow();
        let l = cache.get(&BlockId(1)).expect("laid out");
        l.rects_for(12..14)[0].center()
    })
}

#[gpui::test]
fn a_links_tooltip_shows_only_in_the_active_window(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let at = over_link(&ed, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.link_hover.is_some()), "in the window you're using, it shows");
    // Away and back: in a window that isn't active, no tooltip.
    cx.simulate_mouse_move(gpui::point(gpui::px(1.), gpui::px(1.)), None, Modifiers::none());
    cx.run_until_parked();
    cx.deactivate_window();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.link_hover.is_none()), "in a window in the background, none");
}
