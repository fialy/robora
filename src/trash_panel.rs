//! Deleted Notes as a panel over the editor (`deleted-notes-in-more.md`),
//! opened from the ⋯ menu above Delete, File › Deleted Notes… and the
//! `trash.open` command; behind the same switch (`trash_ui::on`).
//!
//! `Workspace::trash_rows` stays the one "open" flag and its rows, so a
//! restore or Empty in another window still refreshes an open panel
//! (`refresh_trash_everywhere`). It closes on Escape, on a click outside
//! (never on losing the focus: Empty's question takes it) and when a
//! restored note opens. Its keys are its own: ↑/↓ move, Return restores,
//! and nothing reaches the note behind.

use crate::app::Workspace;
use crate::design::{color, dialog};
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, KeyBinding, MouseButton, ParentElement, StatefulInteractiveElement, Styled,
    Window, actions, div, prelude::FluentBuilder, px,
};

actions!(trash, [OpenDeletedNotes, TrashUp, TrashDown, TrashRestore, CloseTrash]);

const CONTEXT: &str = "DeletedNotes";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", TrashUp, Some(CONTEXT)),
        KeyBinding::new("down", TrashDown, Some(CONTEXT)),
        KeyBinding::new("enter", TrashRestore, Some(CONTEXT)),
        KeyBinding::new("escape", CloseTrash, Some(CONTEXT)),
    ]);
}

/// The panel's own state, beside `trash_rows`.
pub struct TrashPanel {
    pub focus: gpui::FocusHandle,
    /// The row Return restores.
    pub selected: usize,
    /// What had the keys before it opened: they go back there.
    back: Option<gpui::FocusHandle>,
    /// A restore or Empty that failed, said in the panel (the editor's
    /// notice would sit under it).
    pub note: Option<String>,
}

impl TrashPanel {
    pub fn new(cx: &mut App) -> Self {
        TrashPanel { focus: cx.focus_handle(), selected: 0, back: None, note: None }
    }
}

impl Workspace {
    /// Open Deleted Notes over the editor, its first row chosen. Nothing
    /// with the switch off.
    pub(crate) fn open_trash_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !crate::trash_ui::on() {
            return false;
        }
        self.trash_rows = Some(crate::trash_ui::rows());
        let p = &mut self.trash_panel;
        p.selected = 0;
        p.note = None;
        if !p.focus.is_focused(window) {
            p.back = window.focused(cx);
        }
        let f = p.focus.clone();
        window.focus(&f, cx);
        cx.notify();
        true
    }

    /// Closed; the keys back where they were (the note if that's gone).
    pub(crate) fn close_trash_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trash_rows.take().is_none() {
            return;
        }
        self.trash_panel.note = None;
        match self.trash_panel.back.take() {
            Some(f) => window.focus(&f, cx),
            None => self.refocus_editor(window, cx),
        }
        cx.notify();
    }

    fn trash_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.trash_rows.as_ref().map_or(0, Vec::len);
        if n == 0 {
            return;
        }
        let p = &mut self.trash_panel;
        p.selected = (p.selected as isize + by).clamp(0, n as isize - 1) as usize;
        cx.notify();
    }

    fn trash_restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let uid = self.trash_rows.as_ref().and_then(|r| r.get(self.trash_panel.selected)).map(|r| r.uid.clone());
        if let Some(uid) = uid {
            self.restore_deleted(&uid, window, cx);
        }
    }
}

/// The panel, when it's open (and the switch on).
pub fn render(ws: &Workspace, window: &Window, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let rows = ws.trash_rows.as_ref()?;
    if !crate::trash_ui::on() {
        return None;
    }
    let view = window.viewport_size();
    let now = crate::trash_ui::now_ms();
    let selected = ws.trash_panel.selected.min(rows.len().saturating_sub(1));
    let small = |t: String| div().text_size(px(12.)).text_color(color::muted_foreground()).child(t);
    let link = |id: gpui::ElementId, sel: String, label: &'static str| {
        div()
            .id(id)
            .debug_selector(move || sel.clone())
            .flex_none()
            .px(px(4.))
            .text_size(px(12.))
            .text_color(color::link())
            .cursor_pointer()
            .child(label)
    };
    let mut list = div().id("trash-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(4.));
    if rows.is_empty() {
        list = list.child(div().id("trash-none").debug_selector(|| "trash-none".into()).px(px(20.)).py(px(8.)).child(small("No deleted notes.".into())));
    }
    for (i, r) in rows.iter().enumerate() {
        let uid = r.uid.clone();
        let title = if r.title.trim().is_empty() { "Untitled".to_string() } else { r.title.clone() };
        list = list.child(
            div()
                .id(("trash-row", i))
                .debug_selector(move || format!("trash-row-{i}"))
                .mx(px(8.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .when(i == selected, |d| d.bg(color::accent()))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.trash_panel.selected = i;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(14.)).overflow_hidden().text_ellipsis().child(title))
                        .child(small(crate::trash_ui::row_line(r, now))),
                )
                .child(link(("trash-restore", i).into(), format!("trash-restore-{i}"), "Restore").on_click(cx.listener(move |ws, _, window, cx| {
                    cx.stop_propagation();
                    ws.restore_deleted(&uid, window, cx);
                }))),
        );
    }
    let card = dialog::alert_card("trash-panel", view)
        .key_context(CONTEXT)
        .track_focus(&ws.trash_panel.focus)
        .on_action(cx.listener(|ws, _: &TrashUp, _, cx| ws.trash_step(-1, cx)))
        .on_action(cx.listener(|ws, _: &TrashDown, _, cx| ws.trash_step(1, cx)))
        .on_action(cx.listener(|ws, _: &TrashRestore, window, cx| ws.trash_restore_selected(window, cx)))
        .on_action(cx.listener(|ws, _: &CloseTrash, window, cx| ws.close_trash_panel(window, cx)))
        .child(div().px(px(20.)).pt(px(16.)).pb(px(6.)).text_size(px(crate::design::shape::dialog_title())).font_weight(FontWeight::SEMIBOLD).child("Deleted Notes"))
        .children(ws.trash_panel.note.clone().map(|n| div().id("trash-note").debug_selector(|| "trash-note".into()).px(px(20.)).pb(px(6.)).text_size(px(12.)).text_color(color::destructive()).child(n)))
        .child(list)
        .child(
            div()
                .px(px(20.))
                .pt(px(6.))
                .pb(px(14.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().child(small("Notes are kept here for 30 days.".into())))
                .when(!rows.is_empty(), |d| d.child(link("trash-empty".into(), "trash-empty".into(), "Empty").on_click(cx.listener(|ws, _, window, cx| ws.empty_trash(window, cx))))),
        );
    Some(
        dialog::backdrop()
            .id("trash-backdrop")
            // A click outside closes it and goes no further: not to the
            // note behind (its caret, a link).
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| {
                cx.stop_propagation();
                ws.close_trash_panel(window, cx);
            }))
            .child(card)
            .into_any_element(),
    )
}
