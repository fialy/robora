//! The side panels' dividers, the same on both sides: an `HIT_W` strip on
//! the panel's inner edge (a `LINE_W` line in the ring colour while hovered
//! or dragged, as every divider shows it: `line`), a drag that follows the
//! pointer anywhere in the window and is saved on release wherever that
//! is, widths kept within `SIDEBAR_MIN_W`..`SIDEBAR_MAX_W` and remembered,
//! and a double-click back to `SIDEBAR_W`.

use crate::app::{SIDEBAR_MAX_W, SIDEBAR_MIN_W, SIDEBAR_W, Workspace};
use crate::design::color;
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    /// The sidebar: its right edge; dragging right widens it.
    Left,
    /// The right panel: its left edge; dragging left widens it.
    Right,
}

impl Side {
    fn key(self) -> &'static str {
        match self {
            Side::Left => "sidebar.width",
            Side::Right => "right.width",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Side::Left => "sidebar-resize",
            Side::Right => "right-resize",
        }
    }

    fn width(self, ws: &mut Workspace) -> &mut f32 {
        match self {
            Side::Left => &mut ws.sidebar_width,
            Side::Right => &mut ws.right_width,
        }
    }

    fn drag(self, ws: &mut Workspace) -> &mut Option<(f32, f32)> {
        match self {
            Side::Left => &mut ws.sidebar_drag,
            Side::Right => &mut ws.right_drag,
        }
    }

    /// The width for a drag from `x0` (width `w0` then) to `x`.
    fn dragged(self, w0: f32, x0: f32, x: f32) -> f32 {
        let dx = x - x0;
        let w = match self {
            Side::Left => w0 + dx,
            Side::Right => w0 - dx,
        };
        w.clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
    }
}

/// The pointer came onto (`true`) or left divider `id`.
pub fn hover(ws: &mut Workspace, id: &'static str, on: bool, cx: &mut Context<Workspace>) {
    if on {
        ws.divider_hover = Some(id);
    } else if ws.divider_hover == Some(id) {
        ws.divider_hover = None;
    }
    cx.notify();
}

fn save(side: Side, ws: &mut Workspace) {
    let w = *side.width(ws);
    crate::persistence::write_meta(side.key(), &format!("{w}"));
}

/// Every divider's grab area: the sidebar's, the right panel's and the AI
/// panel's (the owner, on 1029: one look and feel for all three).
pub const HIT_W: f32 = 12.;
/// The line it shows, hovered or dragged.
pub const LINE_W: f32 = 2.;

/// The line down a divider's middle: the ring colour while the pointer is
/// on the strip (`hovered`) or it's dragged, at once (no fade), else
/// nothing. `id`-lit is drawn only when it shows (for tests).
pub fn line(id: &'static str, lit: bool) -> Div {
    div().w(px(LINE_W)).h_full().when(lit, |d| {
        d.bg(color::ring()).child(div().size_full().debug_selector(move || format!("{id}-lit")))
    })
}

/// The divider on `side`'s panel, which must be `relative()`.
pub fn handle(side: Side, ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let dragging = match side {
        Side::Left => ws.sidebar_drag.is_some(),
        Side::Right => ws.right_drag.is_some(),
    };
    let lit = dragging || ws.divider_hover == Some(side.id());
    div()
        .id(side.id())
        .debug_selector(move || side.id().into())
        .absolute()
        .top_0()
        .bottom_0()
        .map(|d| match side {
            Side::Left => d.right(px(-HIT_W / 2.)),
            Side::Right => d.left(px(-HIT_W / 2.)),
        })
        .w(px(HIT_W))
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .on_hover(cx.listener(move |ws, hovered: &bool, _, cx| hover(ws, side.id(), *hovered, cx)))
        .child(line(side.id(), lit))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count >= 2 {
                    *side.drag(ws) = None;
                    *side.width(ws) = SIDEBAR_W;
                    save(side, ws);
                } else {
                    let w = *side.width(ws);
                    *side.drag(ws) = Some((f32::from(ev.position.x), w));
                }
                cx.notify();
            }),
        )
        .when(dragging, |d| d.child(drag_listeners(side, cx)))
        .into_any_element()
}

/// While dragged: the pointer anywhere in the window, and its release.
fn drag_listeners(side: Side, cx: &mut Context<Workspace>) -> AnyElement {
    let ws = cx.entity();
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let e = ws.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                e.update(cx, |ws, cx| {
                    let Some((x0, w0)) = *side.drag(ws) else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        // Let go where no up came (outside the window).
                        *side.drag(ws) = None;
                        save(side, ws);
                    } else {
                        *side.width(ws) = side.dragged(w0, x0, f32::from(ev.position.x));
                    }
                    cx.notify();
                });
            });
            let e = ws.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                    e.update(cx, |ws, cx| {
                        if side.drag(ws).take().is_some() {
                            save(side, ws);
                        }
                        cx.notify();
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}
