//! A plain click in the AI panel puts the keys in its field, the caret at
//! the end of what's typed (ai-panel-click-focus.md). A plain click is a
//! left press and release within `SLOP` that no control took, with no
//! menu open and no text left selected in a message. Controls act as
//! before; a drag across a message still selects it.

use crate::app::Workspace;
use gpui::{App, Context, InteractiveElement, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Window};

/// Further than this (points) between press and release: a drag, not a
/// click.
pub const SLOP: f32 = 4.;

/// A left press in the panel or its header, until its release.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    at: Point<Pixels>,
    /// A control under it took it (`control`).
    taken: bool,
    /// A menu of the panel's was open: the press is the menu's.
    menu: bool,
}

thread_local! {
    /// A link in the panel was clicked (it opens in the browser): that
    /// click is the link's.
    static LINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Called by a link's click in the panel, before the click is decided.
pub fn link_opened() {
    LINK.with(|l| l.set(true));
}

/// The panel's menus: the history, the models, a chat's ⋯ or right-click.
fn menu_open(ws: &Workspace) -> bool {
    ws.ai_header.history.is_some() || ws.ai_header.models_menu.is_some() || ws.row_menu.is_some()
}

/// On the panel's root and its header row. The press and release are seen
/// first (capture), so a message's editor taking them doesn't hide them;
/// what to do is decided after the click is handled.
pub fn watch<E: InteractiveElement>(el: E, cx: &mut Context<Workspace>) -> E {
    el.capture_any_mouse_down(cx.listener(|ws, ev: &MouseDownEvent, _, _| {
        // A link's sign counts only for the press it comes with.
        LINK.with(|l| l.set(false));
        ws.agent_press = (ev.button == MouseButton::Left).then(|| Press { at: ev.position, taken: false, menu: menu_open(ws) });
    }))
    .capture_any_mouse_up(cx.listener(|ws, ev: &MouseUpEvent, window, cx| {
        if ev.button != MouseButton::Left {
            return;
        }
        let Some(press) = ws.agent_press else { return };
        let moved = ev.position - press.at;
        let far = f32::from(moved.x).hypot(f32::from(moved.y)) > SLOP;
        // Decided once the release has done its work (a control's click,
        // a message's selection), and only for the press it ends.
        cx.defer_in(window, move |ws, window, cx| {
            let link = LINK.with(|l| l.replace(false));
            let Some(p) = ws.agent_press.take() else { return };
            if link || p.taken || p.menu || far || p.at != press.at {
                return;
            }
            ws.agent_plain_click(window, cx);
        });
    }))
}

/// A control in the panel (a copy button, a link, the header's buttons and
/// title): its press is its own, and the keys stay where they are.
pub fn control<E: InteractiveElement>(el: E, cx: &mut Context<Workspace>) -> E {
    el.on_mouse_down(MouseButton::Left, cx.listener(|ws, _, _, _| {
        if let Some(p) = ws.agent_press.as_mut() {
            p.taken = true;
        }
    }))
}

impl Workspace {
    /// A plain click in the panel: the keys to its field, the caret at the
    /// end, nothing typed lost. Not while text is selected in a message
    /// (⌘C copies it), nor once a menu has opened, nor when the field has
    /// the keys already: a click, double-click or shift-click in its own
    /// text placed the caret or the selection there.
    fn agent_plain_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::design::text_field::has_keys(&self.agent_field, window, cx) || menu_open(self) || self.reply_views.values().any(|v| selected(&v.editor, cx)) {
            return;
        }
        self.agent_keys_to_field(window, cx);
    }

    /// The keys to the panel's field, the caret at the end of its text.
    pub(crate) fn agent_keys_to_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_field.update(cx, |f, cx| f.caret_to_end(cx));
        let focus = gpui::Focusable::focus_handle(self.agent_field.read(cx), cx);
        window.focus(&focus, cx);
        cx.notify();
    }
}

fn selected(editor: &gpui::Entity<crate::editor::Editor>, cx: &App) -> bool {
    editor.read(cx).core.sel.is_some_and(|s| !s.is_collapsed())
}

#[cfg(test)]
#[path = "agent_click_tests.rs"]
mod tests;
