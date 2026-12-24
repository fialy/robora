//! The sidebars' + and the row menu's "New Child" add a child in place
//! (docs/tasks/add-child-in-place.md): an "Untitled" row being named,
//! last under its parent, while the open note stays as it was.

use super::Workspace;
use crate::design::menu::MenuItem;
use crate::sidebar::Slot;
use gpui::{Context, ScrollStrategy, Window};
use learning_skills_core::DocId;

/// "New Child" in the open note's ⋯ menu and right-click menu: what
/// Vim's `<space>zc` does, by the same path (`EditorEvent::NewChild`): a
/// child of the open note, opened and named, which Escape takes away
/// while it's blank. Off with no note open. `close` closes the menu.
pub(crate) fn open_child_item(
    ws: &Workspace,
    elem: &'static str,
    close: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> MenuItem {
    MenuItem::new(elem, "New Child").icon("file-plus").disabled(ws.current.is_none()).on_click(cx.listener(move |ws, _, window, cx| {
        close(ws, window, cx);
        ws.new_child_of_open(cx);
    }))
}

impl Workspace {
    /// A child of the open note at the next frame, opened (`render`).
    pub(crate) fn new_child_of_open(&mut self, cx: &mut Context<Self>) {
        self.pending_new_child = true;
        cx.notify();
    }

    /// A new child of `parent`, named in its row in `slot`'s list. Not
    /// opened: the open note keeps its text, caret and scroll. A pinned
    /// parent has two rows; the child is named in the tree's.
    pub(crate) fn add_child_in_place(
        &mut self,
        parent: DocId,
        slot: Slot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DocId> {
        // A row still being named keeps what was typed.
        self.commit_rename(window, cx);
        let id = self.shared.update(cx, |sh, cx| {
            cx.notify();
            let id = sh.library.create_note("", Some(parent))?;
            sh.made_here.insert(id);
            Some(id)
        })?;
        let row = if slot == Slot::Pinned { Slot::Tree } else { slot };
        self.unfold_to(parent, row, cx);
        self.persist_structure(cx);
        // A locked parent's child is locked as soon as it's saved (a lock
        // needs the saved note), before the AI can see it.
        crate::ai_lock_ui::after_create(Some(parent), id);
        self.start_rename(id, Some(row), window, cx);
        self.naming_new = Some(id);
        // Nothing typed yet: the row says so.
        self.rename_field.update(cx, |f, cx| f.set_placeholder("Untitled", cx));
        self.scroll_row_into_view(id, row, cx);
        cx.notify();
        Some(id)
    }

    /// `parent` and the notes above it unfolded in `slot`'s list (the
    /// tree, or the right panel), saved like any unfold.
    pub(crate) fn unfold_to(&mut self, parent: DocId, slot: Slot, cx: &mut Context<Self>) {
        let in_subtree = slot == Slot::Subtree;
        let opened = self.shared.update(cx, |sh, cx| {
            cx.notify();
            let mut opened = false;
            let mut p = Some(parent);
            while let Some(q) = p {
                opened |= if in_subtree { sh.subtree_collapsed.remove(&q) } else { sh.collapsed.remove(&q) };
                p = sh.library.parent(q);
            }
            opened
        });
        if opened {
            if in_subtree {
                self.persist_subtree_collapsed(cx);
            } else {
                self.persist_collapsed(cx);
            }
        }
    }

    fn scroll_row_into_view(&mut self, id: DocId, slot: Slot, cx: &mut Context<Self>) {
        let (rows, scroll) = match self.current.filter(|_| slot == Slot::Subtree) {
            Some(root) => (
                crate::subtree::flat_descendants(self.lib(cx), &self.sh(cx).subtree_collapsed, root),
                &self.subtree_list_scroll,
            ),
            None => (crate::sidebar::flat_rows(self, cx), &self.sidebar_list_scroll),
        };
        if let Some(i) = rows.iter().position(|r| r.0 == id) {
            scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    /// Escape while naming a child just added: with nothing typed it goes,
    /// as a blank note you leave does (`drop_if_left_blank`); after
    /// typing, the title stays. `false` if this isn't that rename. One
    /// made with the Vim key is open: back to its parent, where you were.
    pub(crate) fn escape_new_child(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.naming_new.filter(|n| self.renaming == Some(*n)) else { return false };
        if !self.rename_field.read(cx).text().trim().is_empty() {
            self.commit_rename(window, cx);
            return true;
        }
        self.naming_new = None;
        self.renaming = None;
        if self.current == Some(id) && self.rename_slot.is_none() {
            // Text may have come into it meanwhile.
            self.finish_note(cx);
            self.flush_current(cx);
            let parent = self.lib(cx).parent(id).filter(|_| self.lib(cx).is_blank(id));
            // Leaving it removes it; one with something in it stays open.
            match parent {
                Some(p) => self.open_inner(p, false, window, cx),
                None => self.refocus_editor(window, cx),
            }
            cx.notify();
            return true;
        }
        self.shared.update(cx, |sh, cx| {
            cx.notify();
            super::drop_if_left_blank(&mut sh.library, &mut sh.made_here, id);
        });
        self.persist_structure(cx);
        self.refocus_editor(window, cx);
        cx.notify();
        true
    }
}
