//! Dragging blocks to another place in the note (`docs/design/block-drag.md`):
//! a grip left of the block under the pointer, a line where it will land,
//! scrolling near the edges, and on letting go `Core::move_blocks`, one
//! undo step. Esc, or letting go outside the editor, moves nothing.

use super::*;
use crate::design::tooltip::Tipped;

/// What a block's grip carries: the editor it came from (a drop on
/// another note's editor does nothing) and the blocks it moves.
#[derive(Clone)]
pub struct BlockDrag {
    pub editor: EntityId,
    pub ids: Vec<BlockId>,
    /// Started on a picture's body, not on a grip: it counts only past
    /// `PICTURE_SLOP` from the press (a shorter one is a click).
    pub picture: bool,
}

/// How far a press on a picture moves before it drags the picture. gpui
/// starts a drag at 2 px; under this it shows nothing and moves nothing.
pub(super) const PICTURE_SLOP: f32 = 4.;

/// Blocks being dragged by their grip.
pub(super) struct Moving {
    /// They and what's under each, faded where they are.
    pub ids: Vec<BlockId>,
    /// The pointer, last seen over the editor.
    pub at: Option<Point<Pixels>>,
    /// The last frame that scrolled (for the next one's distance).
    pub scrolled: Option<std::time::Instant>,
}

/// Under the pointer while dragging: how many blocks go.
struct BlockGhost(usize);

impl Render for BlockGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let n = self.0;
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(crate::design::shape::radius_small()))
            .bg(color::popover())
            .border_1()
            .border_color(color::border())
            .text_size(px(crate::design::shape::ui_small()))
            .text_color(color::muted_foreground())
            .child(if n == 1 { "1 block".to_string() } else { format!("{n} blocks") })
    }
}

/// The ghost under the pointer for `n` blocks.
pub(super) fn ghost(n: usize) -> impl Render {
    BlockGhost(n)
}

/// Within this distance of the note's top or bottom, a drag scrolls,
/// faster the closer it is: up to `SCROLL_SPEED` at the edge.
pub(super) const EDGE: f32 = 48.;

/// The grip's tooltip.
pub(super) fn grip_tip(cx: &App) -> String {
    match (crate::shortcuts::key_of(&super::MoveBlockUp, cx), crate::shortcuts::key_of(&super::MoveBlockDown, cx)) {
        (Some(up), Some(down)) => format!("Drag to move ({up} {down} move one block)"),
        _ => "Drag to move".to_string(),
    }
}

impl Editor {
    /// What block `id`'s grip moves: the whole-block selection it's in
    /// (more than one block), or it alone. What's under each comes along
    /// in the core. A group of tries is moved as one.
    pub(super) fn drag_ids(&self, id: BlockId) -> Vec<BlockId> {
        if let Some(sel) = self.core.sel {
            let (s, e) = self.core.ordered(sel);
            let at = |id: BlockId| self.core.doc.blocks.iter().position(|b| b.id == id);
            if let (Some(si), Some(ei)) = (at(s.block), at(e.block))
                && si < ei
            {
                let ids: Vec<BlockId> = self.core.doc.blocks[si..=ei].iter().map(|b| b.id).collect();
                if ids.contains(&id) {
                    return ids;
                }
            }
        }
        let tries = self.core.doc.blocks.iter().position(|b| b.id == id).and_then(|i| self.tries_at(i));
        tries.map_or(vec![id], |r| self.core.doc.blocks[r].iter().map(|b| b.id).collect())
    }

    /// The grip of block `ix` (row `ix + 1`), drawn in the row's left
    /// margin while the pointer is on the row.
    pub(super) fn block_grip(&self, ix: usize, id: BlockId, cx: &mut Context<Self>) -> AnyElement {
        let drag = BlockDrag { editor: cx.entity_id(), ids: self.drag_ids(id), picture: false };
        div()
            .id(("block-grip", ix))
            .debug_selector(move || format!("block-grip-{ix}"))
            .absolute()
            .left(px(10.))
            .top(px(2.))
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::design::shape::radius_small()))
            .cursor(CursorStyle::OpenHand)
            .hover(|d| d.bg(color::muted()))
            .child(crate::design::icons::icon("grip-vertical", 14., color::muted_foreground()))
            .tip(grip_tip(cx), None)
            // The press is the grip's: no caret placed, no text selected.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(drag, |d, _, _, cx| cx.new(|_| BlockGhost(d.ids.len())))
            .into_any_element()
    }

    /// What a press on picture `id`'s body drags: the picture alone.
    pub(super) fn picture_drag(id: BlockId, cx: &Context<Self>) -> BlockDrag {
        BlockDrag { editor: cx.entity_id(), ids: vec![id], picture: true }
    }

    /// A left press on a picture's body at `at`: a drag may start from it,
    /// unless a modifier is held (then it's the editor's press alone).
    pub(super) fn picture_pressed(&mut self, id: BlockId, at: Point<Pixels>, modifiers: Modifiers) {
        self.picture_press = (modifiers == Modifiers::none()).then_some((id, at));
    }

    /// The pointer came onto (or left) block `id`'s row.
    pub(super) fn row_hovered(&mut self, id: BlockId, over: bool, cx: &mut Context<Self>) {
        let now = if over { Some(id) } else if self.grip_row == Some(id) { None } else { self.grip_row };
        if now != self.grip_row {
            self.grip_row = now;
            cx.notify();
        }
    }

    /// Blocks dragged over the editor at `p`: the gap they'd land in, the
    /// moving ones faded, and a scroll near the edges.
    pub(super) fn block_drag_over(&mut self, drag: &BlockDrag, p: Point<Pixels>, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if drag.editor != cx.entity_id() || self.read_only || !self.drag_blocks {
            return;
        }
        if drag.picture && self.block_drag.is_none() {
            // Not yet a picture drag: only from a press on it, without a
            // modifier, and past the slop.
            match self.picture_press {
                Some((id, at)) if drag.ids == [id] && (p - at).magnitude() as f32 >= PICTURE_SLOP => {
                    // The press's text selection ends here; the picture
                    // stays selected.
                    self.drag = None;
                }
                _ => return,
            }
        }
        let inside = bounds.contains(&p);
        let ids = self.core.with_what_is_under(&drag.ids);
        let m = self.block_drag.get_or_insert(Moving { ids, at: None, scrolled: None });
        m.at = inside.then_some(p);
        self.block_drop = inside.then(|| self.drop_gap(p)).flatten();
        cx.notify();
    }

    /// Each frame of a block drag: near the note's top or bottom, scroll
    /// that way (faster the closer), and the line follows what scrolled
    /// in.
    pub(super) fn block_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.list.viewport_bounds();
        let Some(m) = self.block_drag.as_mut() else { return };
        let Some(at) = m.at else {
            m.scrolled = None;
            return;
        };
        let (top, bottom) = (f32::from(at.y - v.top()), f32::from(v.bottom() - at.y));
        let dir = if top < EDGE { -(EDGE - top.max(0.)) / EDGE } else if bottom < EDGE { (EDGE - bottom.max(0.)) / EDGE } else { 0. };
        if dir == 0. {
            m.scrolled = None;
            return;
        }
        let now = std::time::Instant::now();
        let dt = m.scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        m.scrolled = Some(now);
        // The list stops at its top and bottom itself.
        self.scroll_list_by(px(dir * SCROLL_SPEED * dt));
        let d = self.drop_gap(at);
        if d != self.block_drop {
            self.block_drop = d;
            cx.notify();
        }
        window.request_animation_frame();
    }

    /// Let go over the editor: the blocks to the gap, in one undo step.
    pub(super) fn block_dropped(&mut self, drag: &BlockDrag, cx: &mut Context<Self>) {
        self.picture_press = None;
        let at = self.block_drop.take().map(|(at, _)| at);
        self.block_drag = None;
        if drag.editor == cx.entity_id()
            && !self.read_only
            && let Some(at) = at
        {
            let before = self.core.doc.blocks.get(at).map(|b| b.id);
            if self.core.move_blocks(&drag.ids, before) {
                self.reveal = Some(0);
            }
        }
        cx.notify();
    }

    /// The drag ended without a drop here (Esc, or let go elsewhere):
    /// nothing moved, the line and the fading gone.
    pub(super) fn end_block_drag(&mut self, cx: &mut Context<Self>) {
        self.picture_press = None;
        if self.block_drag.take().is_some() | self.block_drop.take().is_some() {
            cx.notify();
        }
    }

    /// Block `id` is being moved (faded where it was).
    pub(super) fn is_moving(&self, id: BlockId) -> bool {
        self.block_drag.as_ref().is_some_and(|m| m.ids.contains(&id))
    }
}

#[cfg(test)]
#[path = "block_drag_tests.rs"]
mod tests;
