//! The right panel's other view (␣ar in Vim's Normal mode): the open
//! note's headings, indented by level. They're the `[[` popup's headings
//! (`Outline::of`): every heading block of the note, in order, its text
//! trimmed. Read from the editor's own blocks at each render, so they
//! follow his typing and the note he opens. A click, or Return with the
//! panel's keys, puts the caret at a heading's start; the heading the
//! caret is under is marked.

use crate::app::Workspace;
use crate::design::{Pointer, color};
use crate::sidebar::{ROW_H, ROW_R, TEXT};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{BlockId, BlockKind};

/// How far each level is indented.
const LEVEL_INDENT: f32 = 12.;

/// The open note's headings: id, level, text.
pub(crate) fn headings(ws: &Workspace, cx: &App) -> Vec<(BlockId, u8, String)> {
    let blocks = &ws.editor.read(cx).core.doc.blocks;
    crate::editor::wikilink::Outline::of(blocks)
        .headings
        .into_iter()
        .map(|(id, text)| {
            let level = blocks.iter().find(|b| b.id == id).map_or(1, |b| match b.kind {
                BlockKind::Heading { level } => level,
                _ => 1,
            });
            (id, level, text)
        })
        .collect()
}

/// The heading the caret is under: the last one at or above its block.
pub(crate) fn current(ws: &Workspace, cx: &App) -> Option<BlockId> {
    let core = &ws.editor.read(cx).core;
    let caret = core.sel?.caret.block;
    let at = core.doc.blocks.iter().position(|b| b.id == caret)?;
    core.doc.blocks[..=at].iter().rev().find(|b| matches!(b.kind, BlockKind::Heading { .. })).map(|b| b.id)
}

/// The headings shown (level, text) and the current one.
#[cfg(test)]
pub(crate) type Listed = Option<(Vec<(u8, String)>, Option<BlockId>)>;

/// `Listed`, while the outline is showing.
#[cfg(test)]
pub(crate) fn listed(ws: &Workspace, cx: &App) -> Listed {
    (ws.subtree_open && ws.subtree_outline).then(|| (headings(ws, cx).into_iter().map(|(_, l, t)| (l, t)).collect(), current(ws, cx)))
}

impl Workspace {
    /// ␣ar: the right panel on the outline (opening it), or back on the
    /// notes under this one. Kept as the panel's open state is.
    pub(crate) fn toggle_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outline = !(self.subtree_open && self.subtree_outline);
        self.subtree_outline = outline;
        self.outline_highlight = None;
        crate::persistence::write_meta("subtree.view", if outline { "outline" } else { "notes" });
        if !self.subtree_open {
            self.toggle_subtree(window, cx);
        }
        cx.notify();
    }

    /// The caret to heading `id`'s start, in view (`reveal_block`), and
    /// the keys in the note.
    pub(crate) fn go_to_heading(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_keys_gone(cx);
        self.outline_highlight = None;
        self.editor.update(cx, |ed, cx| {
            let Some(i) = ed.core.doc.blocks.iter().position(|b| b.id == id) else { return };
            ed.reveal_block(i, cx);
        });
        self.refocus_editor(window, cx);
        cx.notify();
    }

    /// j / k on the outline, with the panel's keys.
    pub(crate) fn outline_step(&mut self, dir: i32, cx: &mut Context<Self>) {
        let rows = headings(self, cx);
        if rows.is_empty() {
            return;
        }
        let at = self.outline_highlight.and_then(|h| rows.iter().position(|r| r.0 == h));
        let to = match at {
            None => 0,
            Some(i) => (i as i32 + dir).clamp(0, rows.len() as i32 - 1) as usize,
        };
        self.outline_highlight = Some(rows[to].0);
        self.outline_scroll.scroll_to_item(to);
        cx.notify();
    }
}

pub fn render(ws: &Workspace, window: &Window, cx: &mut Context<Workspace>) -> AnyElement {
    let rows = headings(ws, cx);
    let now = current(ws, cx);
    let keyed = ws.panel_with_keys(window).is_some_and(|p| ws.panel_ring(p)).then_some(ws.outline_highlight).flatten();
    let empty = rows.is_empty();
    div()
        .id("outline-panel")
        .w(px(ws.right_w()))
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .pt(px(20.))
        .child(
            div()
                .pl(px(16.))
                .pr(px(8.))
                .mb(px(8.))
                .text_size(px(crate::design::shape::ui_caption()))
                .text_color(color::muted_foreground())
                .child("OUTLINE"),
        )
        .when(empty, |d| {
            d.child(
                div()
                    .debug_selector(|| "outline-empty".into())
                    .px(px(16.))
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .child("No headings in this note."),
            )
        })
        .child(
            div().id("outline-rows").flex_1().min_h_0().overflow_y_scroll().track_scroll(&ws.outline_scroll).px(px(8.)).flex().flex_col().gap(px(1.)).children(rows.into_iter().enumerate().map(
                |(i, (id, level, text))| {
                    let on = keyed == Some(id) || keyed.is_none() && now == Some(id);
                    div()
                        .id(("outline-row", i))
                        .debug_selector(move || format!("outline-row-{i}"))
                        .h(px(ROW_H))
                        .flex_none()
                        .pl(px(8. + LEVEL_INDENT * f32::from(level.saturating_sub(1))))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(ROW_R))
                        .text_size(px(TEXT))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .cursor_control()
                        .relative()
                        .when(on, |d| d.bg(color::sidebar_selected()).text_color(color::sidebar_text_on()))
                        // The heading with the panel's keys: the sidebar's ring.
                        .when(keyed == Some(id), |d| {
                            let at = ws.panel_key_row.clone();
                            d.child(
                                div()
                                    .debug_selector(|| "panel-key-row".into())
                                    .absolute()
                                    .inset_0()
                                    .rounded(px(ROW_R))
                                    .border_2()
                                    .border_color(color::ring())
                                    .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).size_full()),
                            )
                        })
                        .when(!on, |d| d.text_color(color::sidebar_text()).hover(|s| s.bg(color::sidebar_hover())))
                        .child(if text.is_empty() { "Untitled heading".to_string() } else { text })
                        .on_click(cx.listener(move |ws, _, window, cx| ws.go_to_heading(id, window, cx)))
                },
            )),
        )
        .into_any_element()
}
