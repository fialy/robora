//! The right-click menu of a reply or of your message in the AI panel
//! (both read-only editors): Copy, Copy Message, Select All, on a
//! finished reply Insert into Note (Insert Selection into Note with a
//! part selected), and on a link Open and Copy Link Address. Nothing that edits, no spelling, no
//! picture items.

use super::spell::ContextMenu;
use super::{Editor, EditorEvent, LinkOpen};
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use gpui::*;

/// The insert item's reason, greyed, when no note is open.
pub const INSERT_NEEDS_NOTE: &str = "Open a note first";
/// Its reason when the selection holds nothing to insert.
pub const INSERT_NOTHING: &str = "Nothing selected to insert";

impl Editor {
    /// A right press on a reply or a message: the keys come here, a
    /// selection stays as it is, and the menu opens (with a link's rows
    /// on a link).
    pub(super) fn message_right_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // What Insert Selection into Note puts in is taken now: a click
        // later puts this in, whatever has changed meanwhile.
        self.insert_taken = self.core.sel.filter(|s| !s.is_collapsed()).map(|s| {
            let doc = learning_skills_core::Document { blocks: self.core.selected_blocks(s), ..Default::default() };
            learning_skills_core::format::markdown::to_markdown(&doc)
        });
        let link = self
            .hit(ev.position)
            .and_then(|(pos, _)| self.link_under(pos))
            .or_else(|| self.web_address_under(ev.position))
            .map(|(l, _)| l);
        self.open_menu(ContextMenu { at: ev.position, word: None, table: None, link, solid: None }, cx);
    }

    /// The insert item as the menu shows it: its label (a selection was
    /// taken, or the whole reply), whether it can be used, and why not.
    /// A selection that gave nothing to insert is greyed, never the whole
    /// reply instead.
    pub(crate) fn insert_item(&self) -> (&'static str, bool) {
        let label = if self.insert_taken.is_some() { "Insert Selection into Note" } else { "Insert into Note" };
        (label, self.insert_note_open && self.insert_taken.as_deref().is_none_or(|md| !md.trim().is_empty()))
    }

    fn insert_hint(&self) -> &'static str {
        if self.insert_note_open { INSERT_NOTHING } else { INSERT_NEEDS_NOTE }
    }

    pub(super) fn message_menu(&self, menu: &ContextMenu, cx: &mut Context<Self>) -> AnyElement {
        let has_sel = self.core.sel.is_some_and(|s| !s.is_collapsed());
        let mut pop = Popover::new(("message-menu", self.spell.menus))
            .on_dismiss(cx.listener(|ed, _: &(), _, cx| ed.close_menu(cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if let Some(l) = menu.link.clone() {
            let hit = l.hit.clone();
            pop = pop.child(
                MenuItem::new("msg-link-open", "Open").on_click(cx.listener(move |ed, _, _, cx| ed.open_link_from_menu(&hit, LinkOpen::Here, cx))),
            );
            pop = pop.children(super::link_open::browser_row("msg-link-browser", &l.hit, cx));
            let address = l.address.clone();
            pop = pop
                .child(MenuItem::new("msg-link-copy", "Copy Link Address").on_click(cx.listener(move |ed, _, _, cx| {
                    ed.close_menu(cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                })))
                .child(MenuSeparator::new());
        }
        if self.insertable {
            let (label, on) = self.insert_item();
            let mut item = MenuItem::new("msg-insert", label).disabled(!on).on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                cx.emit(EditorEvent::InsertMessage(ed.insert_taken.clone()));
            }));
            if !on {
                item = item.hint(self.insert_hint());
            }
            pop = pop.child(item).child(MenuSeparator::new());
        }
        pop = pop
            .child(MenuItem::new("msg-copy", "Copy").disabled(!has_sel).on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                if let Some(sel) = ed.core.sel.filter(|s| !s.is_collapsed()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(crate::reply_pictures::for_copy(ed.core.selected_text(sel))));
                }
            })))
            .child(MenuItem::new("msg-copy-all", "Copy Message").on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                cx.emit(EditorEvent::CopyMessage);
            })))
            .child(MenuItem::new("msg-select-all", "Select All").on_click(cx.listener(|ed, _, window, cx| {
                ed.close_menu(cx);
                window.focus(&ed.focus, cx);
                ed.core.select_all();
                cx.notify();
            })));
        deferred(anchored().position(menu.at).snap_to_window_with_margin(px(EDGE)).child(pop))
            .with_priority(1)
            .into_any_element()
    }
}
