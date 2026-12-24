//! Right-click menus (`docs/design/right-click-menus.md`): a right press,
//! or a Control-click (the macOS way), opens the place's menu at the
//! pointer. Each menu is the one that place already has (a row's is its
//! ⋯ menu), drawn the same way (`sidebar::row_menu_overlay`), so every
//! item runs the same function as its button or key.

use crate::app::Workspace;
use crate::sidebar::{RowKey, RowMenu};
use gpui::{Anchor, Context, MouseButton, MouseDownEvent, Pixels, Point, Window};

/// Whether a press asks for a menu: the right button, or the left one
/// with Control.
pub(crate) fn asks(ev: &MouseDownEvent) -> bool {
    ev.button == MouseButton::Right || (ev.button == MouseButton::Left && ev.modifiers.control)
}

/// A sidebar row's menu, opened at `at` (its top-left corner there; it
/// moves in to stay inside the window), with the keys.
pub(crate) fn open_row(ws: &mut Workspace, row: RowKey, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Workspace>) {
    // From a row of the history: it gives way.
    ws.ai_header.history = None;
    ws.row_menu = Some(RowMenu { row, pos: at, corner: Anchor::TopLeft });
    window.focus(&ws.row_menu_focus, cx);
    cx.notify();
}

/// A row's right-click and Control-click: its menu (`open_row`) at the
/// pointer. Before the row's own presses, so a Control-click neither
/// opens nor drags it.
pub(crate) fn on_row(row: gpui::Stateful<gpui::Div>, key: RowKey, cx: &Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    use gpui::InteractiveElement as _;
    row.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            open_row(ws, key, ev.position, window, cx);
        }),
    )
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
            if asks(ev) {
                cx.stop_propagation();
                open_row(ws, key, ev.position, window, cx);
            }
        }),
    )
}

#[cfg(test)]
#[path = "context_menu_tests.rs"]
mod tests;
