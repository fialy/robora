//! ⇧F10, the keyboard's way to the right-click menu (a Mac keyboard has
//! no menu key): the menu a right-click would open, for where the caret
//! is. Through the same `on_right_press`, so it's the same menu.

use super::Editor;
use gpui::*;

impl Editor {
    pub(super) fn open_menu_from_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A reply or a message with nothing selected: its first line.
        if self.read_only && self.core.sel.is_none() {
            let first = self.core.doc.blocks.first().and_then(|b| self.text_cache.borrow().get(&b.id).map(|l| l.bounds.origin));
            if let Some(at) = first {
                let ev = MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false };
                self.on_right_press(&ev, window, cx);
            }
            return;
        }
        let Some(caret) = self.core.sel.map(|s| s.caret) else { return };
        // On a picture: its box; else the caret's line, halfway down.
        // (`on_right_press` tells a picture by its box.)
        let picture = self.images.boxes.borrow().get(&caret.block).copied();
        let at = match picture {
            Some(b) => b.center(),
            None => {
                let Some(c) = self.caret_bounds() else { return };
                point(c.origin.x, c.origin.y + c.size.height / 2.)
            }
        };
        let ev = MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false };
        self.on_right_press(&ev, window, cx);
    }
}
