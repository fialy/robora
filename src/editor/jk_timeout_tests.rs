//! `jk` in Insert leaves it only within a second (jk-timeout.md), through
//! the editor's own typing and GPUI's test clock.

use super::Editor;
use gpui::{AppContext, Context, Entity, Focusable, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, px, size};
use learning_skills_core::editor::vim::Mode;
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};
use std::time::Duration;

struct Root(Entity<Editor>);
impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    let mut b = Block::new(BlockId(1), BlockKind::Text);
    b.text = RichText::plain("ab");
    let doc = Document { blocks: vec![b], ..Document::default() };
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::editor::vim::init(cx);
    });
    let (root, cx) = cx.add_window_view(|_, cx| Root(cx.new(|cx| Editor::with_doc(cx, doc))));
    cx.simulate_resize(size(px(700.), px(600.)));
    let ed = root.read_with(cx, |r, _| r.0.clone());
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(1), offset: 1 }));
        let f = ed.focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    (ed, cx)
}

fn typed(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (String, Mode) {
    ed.read_with(cx, |ed, _| (ed.core.doc.blocks[0].text.text.clone(), ed.vim.mode))
}

fn jk_after(ms: u64, cx: &mut TestAppContext) -> (String, Mode) {
    let (ed, cx) = open(cx);
    cx.simulate_keystrokes("i j");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.simulate_keystrokes("k");
    cx.run_until_parked();
    typed(&ed, cx)
}

#[gpui::test]
fn jk_typed_quickly_leaves_insert(cx: &mut TestAppContext) {
    assert_eq!(jk_after(200, cx), ("ab".into(), Mode::Normal));
}

#[gpui::test]
fn jk_typed_slowly_is_text(cx: &mut TestAppContext) {
    assert_eq!(jk_after(500, cx), ("ajkb".into(), Mode::Insert));
}
