//! The AI panel's activity list (`docs/design/ai-control.md` §4): a
//! fold-out line above the composer, "What the assistant did (3)", one
//! line per action, newest first: what it did, the time, and **Undo** or
//! "Undone". Clicking a line opens the note and tints what changed.
//!
//! Built from the journal (`ai_journal`), so the list and undo can't
//! disagree. Reads and navigation aren't in it; refusals and questions
//! you kept are.

use crate::app::Workspace;
use crate::design::{Pointer, color, icon, shape};
use gpui::*;

/// One line of the list, as it's drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: u64,
    pub what: String,
    pub time: String,
    /// `Some(true)`: undone; `Some(false)`: can be undone; `None`:
    /// nothing to undo (a refusal, a question).
    pub undone: Option<bool>,
    /// What its undo couldn't simply put back, said instead of "Undone".
    pub outcome: Option<String>,
}

/// The list's lines, newest first.
pub fn rows(lib: &learning_skills_core::Library) -> Vec<Row> {
    let j = crate::ai_journal::journal();
    j.entries
        .iter()
        .rev()
        .map(|e| Row { id: e.id, what: e.what.clone(), time: crate::ai_journal::clock(e.at), undone: e.can_undo().then(|| e.is_undone(lib)), outcome: e.outcome.clone() })
        .collect()
}

/// The fold-out line's words.
pub fn heading(n: usize) -> String {
    format!("What the assistant did ({n})")
}

impl Workspace {
    /// A line clicked: its note opened, the blocks it changed tinted.
    pub(crate) fn show_ai_entry(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = crate::ai_journal::journal().entries.iter().find(|e| e.id == id).cloned() else { return };
        let Some(note) = e.notes.iter().map(|t| t.id).find(|&n| self.lib(cx).contains(n)) else { return };
        self.open(note, window, cx);
        let ids = e.changed_blocks(note);
        self.editor.update(cx, |ed, cx| {
            ed.light_blocks(ids, crate::editor::wikilink::HIGHLIGHT, cx);
        });
        cx.notify();
    }
}

/// The list, when the AI has done something this run.
pub fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let rows = rows(ws.lib(cx));
    if rows.is_empty() {
        return None;
    }
    let open = ws.activity_open;
    let small = shape::ui_text() - 1.;
    let toggle = div()
        .id("ai-activity-toggle")
        .debug_selector(|| "ai-activity-toggle".into())
        .flex()
        .items_center()
        .gap(px(4.))
        .cursor_control()
        .text_size(px(small))
        .text_color(color::muted_foreground())
        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., color::muted_foreground()))
        .child(heading(rows.len()))
        .on_click(cx.listener(|ws, _, _, cx| {
            ws.activity_open = !ws.activity_open;
            cx.notify();
        }));
    let list = open.then(|| {
        crate::design::scroll::vertical(div().id("ai-activity-list"))
            .max_h(px(180.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows.into_iter().map(|r| {
                let id = r.id;
                let row_sel = format!("ai-activity-row-{id}");
                let undo_sel = format!("ai-activity-undo-{id}");
                let outcome = r.outcome.clone();
                let end = match r.undone {
                    Some(false) => Some(
                        div()
                            .id(SharedString::from(undo_sel.clone()))
                            .debug_selector(move || undo_sel.clone())
                            .px(px(6.))
                            .rounded(px(shape::radius()))
                            .cursor_control()
                            .text_color(color::foreground())
                            .hover(|d| d.bg(color::muted()))
                            .child("Undo")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                cx.stop_propagation();
                                ws.undo_ai_entry(id, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    ),
                    Some(true) => Some(
                        div()
                            .debug_selector(move || format!("ai-activity-undone-{id}"))
                            .text_color(color::muted_foreground())
                            .child(SharedString::from(outcome.unwrap_or_else(|| "Undone".into())))
                            .into_any_element(),
                    ),
                    None => None,
                };
                div()
                    .id(SharedString::from(row_sel.clone()))
                    .debug_selector(move || row_sel.clone())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(shape::radius()))
                    .cursor_control()
                    .hover(|d| d.bg(color::muted()))
                    .text_size(px(small))
                    .child(div().flex_1().min_w_0().text_color(color::foreground()).child(r.what))
                    .child(div().text_color(color::muted_foreground()).child(r.time))
                    .children(end)
                    .on_click(cx.listener(move |ws, _, window, cx| ws.show_ai_entry(id, window, cx)))
            }))
    });
    Some(
        div()
            .debug_selector(|| "ai-activity".into())
            .mx(px(12.))
            .mb(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(toggle)
            .children(list)
            .into_any_element(),
    )
}

#[cfg(test)]
#[path = "ai_activity_tests.rs"]
mod tests;
