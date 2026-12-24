//! Keys to move between the editor, the AI panel and the sidebars
//! (`docs/tasks/focus-keys.md`): ⌘0 back to the note, ⌘⌥L and ⌘⌥R giving
//! the left sidebar or the right panel the keys, ⌘⌥T the tab bar (← → h l
//! along it, Return to switch, x to close, ⇧F10 its menu), and Ctrl+W
//! h / l / w in Vim's Normal mode along the open panels, k / j up to the
//! tab bar and back.
//!
//! A panel with the keys holds `Workspace::panel_focus` (an empty box in
//! the window, key context `PanelKeys`), so j / k / Return / h / l / ⇧F10
//! / Escape are its own only then and never reach the editor's Vim keys.

use crate::app::Workspace;
use crate::sidebar::{RowKey, Slot};
use gpui::*;
use learning_skills_core::DocId;

/// The key context while a panel has the keys.
pub const CONTEXT: &str = "PanelKeys";

/// Which panel has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKeys {
    /// The left sidebar's notes.
    Sidebar,
    /// The right panel: the notes under the open one.
    Subtree,
    /// The tab bar: ← → h l move along it (tabs don't fold).
    Tabs,
}

impl PanelKeys {
    /// The rows' slot in `sidebar::doc_row`.
    pub fn slot(self) -> Slot {
        match self {
            PanelKeys::Sidebar => Slot::Tree,
            PanelKeys::Subtree | PanelKeys::Tabs => Slot::Subtree,
        }
    }
}

actions!(
    panel_keys,
    [
        /// j, ↓: the highlight one row down, without opening.
        PanelDown,
        /// k, ↑: one row up.
        PanelUp,
        /// gg: the highlight on the first row.
        PanelFirst,
        /// G: on the last row.
        PanelLast,
        /// Return: the highlighted note opens, and the note has the keys.
        PanelOpen,
        /// h, ←: fold the row, or up to its parent.
        PanelFold,
        /// l, →: unfold the row.
        PanelUnfold,
        /// Space: fold an open row, unfold a folded one; a row without
        /// children, the tab bar and the outline: nothing.
        PanelToggleFold,
        /// ⇧F10: the row's menu, at the row.
        PanelMenu,
        /// Escape, q: back to the note.
        PanelLeave,
        /// ]n: the highlight to the next note at its level or higher.
        PanelNextSibling,
        /// [n: the previous one.
        PanelPrevSibling,
        /// ]N: the last note under the same parent.
        PanelLastSibling,
        /// [N: the first one.
        PanelFirstSibling,
        /// ⌥←: the sidebar with the keys narrower.
        PanelNarrower,
        /// ⌥→: wider.
        PanelWider,
        /// Ctrl+W h: one place left (sidebar, note, right panel, AI field).
        FocusLeft,
        /// Ctrl+W l: one place right.
        FocusRight,
        /// Ctrl+W w: the next place, round again after the last.
        FocusNext,
        /// Ctrl+W k: up from the note to the tab bar.
        FocusUp,
        /// Ctrl+W j: down from the tab bar to the note.
        FocusDown,
        /// x in the tab bar: close the ringed tab (⌘⇧T reopens it).
        PanelClose,
    ]
);

/// The panel keys for Settings › Shortcuts (`shortcuts`), as bound in
/// `init`. A test checks each one.
pub(crate) const SHOWN_KEYS: &[crate::shortcuts::Shown] = {
    use crate::shortcuts::{Group, Shown};
    &[
    Shown { group: Group::VimPanel, name: "A row down", keys: &["j"], action: "panel_keys::PanelDown", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "A row down", keys: &["down"], action: "panel_keys::PanelDown", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "A row up", keys: &["k"], action: "panel_keys::PanelUp", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "A row up", keys: &["up"], action: "panel_keys::PanelUp", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The first row", keys: &["g g"], action: "panel_keys::PanelFirst", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The last row", keys: &["shift-g"], action: "panel_keys::PanelLast", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Open the row", keys: &["enter"], action: "panel_keys::PanelOpen", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Fold, or up to the parent", keys: &["h"], action: "panel_keys::PanelFold", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Fold, or up to the parent", keys: &["left"], action: "panel_keys::PanelFold", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Unfold", keys: &["l"], action: "panel_keys::PanelUnfold", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Unfold", keys: &["right"], action: "panel_keys::PanelUnfold", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Fold or unfold", keys: &["space"], action: "panel_keys::PanelToggleFold", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The row's menu", keys: &["shift-f10"], action: "panel_keys::PanelMenu", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Back to the note", keys: &["escape"], action: "panel_keys::PanelLeave", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "Back to the note", keys: &["q"], action: "panel_keys::PanelLeave", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The next note at its level", keys: &["] n"], action: "panel_keys::PanelNextSibling", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The previous note at its level", keys: &["[ n"], action: "panel_keys::PanelPrevSibling", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The last note under the same parent", keys: &["] shift-n"], action: "panel_keys::PanelLastSibling", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The first note under the same parent", keys: &["[ shift-n"], action: "panel_keys::PanelFirstSibling", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The sidebar narrower", keys: &["alt-left"], action: "panel_keys::PanelNarrower", context: Some(CONTEXT) },
    Shown { group: Group::VimPanel, name: "The sidebar wider", keys: &["alt-right"], action: "panel_keys::PanelWider", context: Some(CONTEXT) },
    Shown { group: Group::Tabs, name: "Close the tab (the tab bar has the keys)", keys: &["x"], action: "panel_keys::PanelClose", context: Some(CONTEXT) },
    Shown { group: Group::Panels, name: "The keys up to the tab bar (Vim Normal mode)", keys: &["ctrl-w k"], action: "panel_keys::FocusUp", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys down from the tab bar (Vim Normal mode)", keys: &["ctrl-w j"], action: "panel_keys::FocusDown", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys one place left (Vim Normal mode)", keys: &["ctrl-w h"], action: "panel_keys::FocusLeft", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys one place right (Vim Normal mode)", keys: &["ctrl-w l"], action: "panel_keys::FocusRight", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys to the next place (Vim Normal mode)", keys: &["ctrl-w w"], action: "panel_keys::FocusNext", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys one place left (Vim Normal mode)", keys: &["alt-h"], action: "panel_keys::FocusLeft", context: Some(crate::editor::vim::CONTEXT) },
    Shown { group: Group::Panels, name: "The keys one place right (Vim Normal mode)", keys: &["alt-l"], action: "panel_keys::FocusRight", context: Some(crate::editor::vim::CONTEXT) },
    ]
};

/// How many notes the right panel remembers its row for.
const REMEMBERED_ROWS: usize = 64;

/// How far ⌥← ⌥→ resize the sidebar.
const RESIZE_STEP: f32 = 20.;

pub fn init(cx: &mut App) {
    let p = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("j", PanelDown, p),
        KeyBinding::new("down", PanelDown, p),
        KeyBinding::new("k", PanelUp, p),
        KeyBinding::new("up", PanelUp, p),
        // As in ⌘K's list (list_keys) and Vim. No other g-key is bound
        // here, so a lone g waits for nothing.
        KeyBinding::new("g g", PanelFirst, p),
        KeyBinding::new("shift-g", PanelLast, p),
        KeyBinding::new("enter", PanelOpen, p),
        KeyBinding::new("h", PanelFold, p),
        KeyBinding::new("left", PanelFold, p),
        KeyBinding::new("l", PanelUnfold, p),
        KeyBinding::new("right", PanelUnfold, p),
        // Here only: the Vim leader Space lives in the editor (vim.rs).
        KeyBinding::new("space", PanelToggleFold, p),
        KeyBinding::new("shift-f10", PanelMenu, p),
        KeyBinding::new("x", PanelClose, p),
        KeyBinding::new("escape", PanelLeave, p),
        KeyBinding::new("q", PanelLeave, p),
        KeyBinding::new("] n", PanelNextSibling, p),
        KeyBinding::new("[ n", PanelPrevSibling, p),
        KeyBinding::new("] shift-n", PanelLastSibling, p),
        KeyBinding::new("[ shift-n", PanelFirstSibling, p),
        // His Neovim's ⌥ arrows resizing a split.
        KeyBinding::new("alt-left", PanelNarrower, p),
        KeyBinding::new("alt-right", PanelWider, p),
    ]);
    // Ctrl+W: in Vim's Normal (and Visual) mode, and in a panel with the
    // keys, so the way back is the same.
    for c in [crate::editor::vim::CONTEXT, CONTEXT] {
        cx.bind_keys([
            KeyBinding::new("ctrl-w h", FocusLeft, Some(c)),
            KeyBinding::new("ctrl-w l", FocusRight, Some(c)),
            KeyBinding::new("ctrl-w w", FocusNext, Some(c)),
            KeyBinding::new("ctrl-w k", FocusUp, Some(c)),
            KeyBinding::new("ctrl-w j", FocusDown, Some(c)),
            // His Neovim's ⌥h / ⌥l (mapped there to Ctrl+W h / l). gpui
            // reads ⌥h as h with ⌥ held, not as the "˙" it types, on US
            // and Dutch alike. Not in Insert or a text field: there ⌥
            // types its character as always.
            KeyBinding::new("alt-h", FocusLeft, Some(c)),
            KeyBinding::new("alt-l", FocusRight, Some(c)),
        ]);
    }
}

/// `]n` `[n` (`edge` false) or `]N` `[N` from `id`: by the tree, as the
/// Neovim plugin goes (`learning_skills_core::tree_nav`).
pub fn sibling(lib: &learning_skills_core::Library, id: DocId, forward: bool, edge: bool) -> Option<DocId> {
    if edge { learning_skills_core::tree_nav::edge(lib, id, forward) } else { learning_skills_core::tree_nav::step(lib, id, forward) }
}

/// A place along the window, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Sidebar,
    Tabs,
    Note,
    Subtree,
    Field,
}

impl Workspace {
    /// The panel that has the keys now, if any.
    pub fn panel_with_keys(&self, window: &Window) -> Option<PanelKeys> {
        self.panel_keys.filter(|_| self.panel_focus.is_focused(window))
    }

    /// Whether panel `p` shows its ring: it has the keys, and not from a
    /// mouse click with no key pressed since.
    pub fn panel_ring(&self, p: PanelKeys) -> bool {
        self.panel_keys == Some(p) && !self.panel_keys_by_click
    }

    /// The row panel `p` has highlighted for its keys.
    pub fn panel_row(&self, p: PanelKeys) -> Option<DocId> {
        match p {
            PanelKeys::Sidebar => self.sidebar_highlight,
            PanelKeys::Subtree => self.subtree_highlight,
            PanelKeys::Tabs => self.tab_highlight,
        }
    }

    /// Panel `p`'s rows, as drawn (folded rows' children left out).
    fn panel_rows(&self, p: PanelKeys, cx: &App) -> Vec<DocId> {
        match p {
            PanelKeys::Sidebar => self.sidebar_flat(cx),
            PanelKeys::Subtree => match self.current {
                Some(root) => crate::subtree::flat_descendants(self.lib(cx), &self.sh(cx).subtree_collapsed, root).into_iter().map(|(id, _, _)| id).collect(),
                None => Vec::new(),
            },
            PanelKeys::Tabs => self.tabs.tabs().iter().map(|t| t.id).collect(),
        }
    }

    /// The right panel's row `id` is where its keys were for the open
    /// note (highlighted, opened or clicked): they come back to it.
    pub(crate) fn remember_subtree_row(&mut self, id: DocId) {
        let Some(root) = self.current else { return };
        self.subtree_rows.retain(|&(r, _)| r != root);
        self.subtree_rows.push((root, id));
        let over = self.subtree_rows.len().saturating_sub(REMEMBERED_ROWS);
        self.subtree_rows.drain(..over);
    }

    /// Where the right panel's keys start among `rows` (the open note's):
    /// the row they were on last time; hidden in a folded row, that row;
    /// gone or none, the first.
    fn subtree_start(&self, rows: &[DocId], cx: &App) -> Option<DocId> {
        let root = self.current?;
        let mut at = self.subtree_rows.iter().find(|&&(r, _)| r == root).map(|&(_, id)| id);
        while let Some(id) = at {
            if rows.contains(&id) {
                return Some(id);
            }
            at = self.lib(cx).parent(id).filter(|&p| p != root);
        }
        rows.first().copied()
    }

    /// ⌘⌥L or ⌘⌥R: panel `p` takes the keys, opening it if it's closed.
    /// The sidebar starts on the open note's row; the right panel on the
    /// row it was on for this note, else its first (the outline on the
    /// heading the caret is under), so the ring shows at once.
    pub fn give_panel_keys(&mut self, p: PanelKeys, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_takes_keys(p, false, window, cx);
    }

    /// `give_panel_keys`, or (`by_click`) the same for a mouse click: no
    /// ring, no row in the right panel, and its list not scrolled.
    fn panel_takes_keys(&mut self, p: PanelKeys, by_click: bool, window: &mut Window, cx: &mut Context<Self>) {
        match p {
            PanelKeys::Sidebar => {
                if !self.sidebar_open {
                    self.toggle_sidebar(window, cx);
                }
                self.sidebar_tab = crate::sidebar::SidebarTab::Notes;
                self.sidebar_highlight = self.current;
            }
            PanelKeys::Subtree => {
                if !self.subtree_open {
                    self.toggle_subtree(window, cx);
                }
                // On the row it was on, else its first, so the ring shows
                // the keys came here (none while the note has no notes
                // under it); in view, as it can be far down. After a
                // click: no row, and the list stays where it is (the
                // first key there brings the ring and the row into view).
                let rows = self.panel_rows(PanelKeys::Subtree, cx);
                self.subtree_highlight = if by_click { None } else { self.subtree_start(&rows, cx) };
                if let Some(i) = self.subtree_highlight.and_then(|id| rows.iter().position(|&r| r == id)) {
                    self.subtree_list_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
                // On the outline: the heading the caret is under, ringed.
                self.outline_highlight = crate::outline::current(self, cx);
            }
            // On the open tab.
            PanelKeys::Tabs => self.tab_highlight = self.tabs.active_tab().map(|t| t.id),
        }
        self.panel_keys = Some(p);
        self.panel_keys_by_click = by_click;
        window.focus(&self.panel_focus, cx);
        cx.notify();
    }

    /// A mouse click in a side panel gives it the keys, as ⌘⌥L and ⌘⌥R
    /// do, but draws no ring (the owner, 2026-12-24: no box after a
    /// click): the ring shows at the first key pressed there. It runs
    /// after the click's own work, so a clicked row's note is open first.
    /// The right panel then shows that note's rows, none of them
    /// highlighted (none is the open note) and the list not scrolled; the
    /// first key (Return too) lands on the row it was on for that note,
    /// else the first. Not
    /// while a name is being typed (a double-click, the + button) or a
    /// menu is open, nor for the release that ends a drag. Typing then
    /// goes to the panel's keys, as after ⌘⌥L, until Escape, ⌘0 or a
    /// click in the note.
    pub fn clicked_in_panel(&mut self, p: PanelKeys, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some()
            || self.chat_renaming.is_some()
            || self.session_renaming.is_some()
            || self.row_menu.is_some()
            || self.row_drag.as_ref().is_some_and(|d| d.started)
        {
            return;
        }
        self.panel_takes_keys(p, true, window, cx);
    }

    /// ⌘0: the note has the keys, from anywhere. The panels stay open.
    pub fn keys_to_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_keys_gone(cx);
        self.refocus_editor(window, cx);
        cx.notify();
    }

    /// The panel lost the keys (Escape, ⌘0, a click elsewhere, its menu):
    /// the sidebar's highlight back on the open note, the right panel's
    /// gone, so no second row looks selected.
    pub(crate) fn panel_keys_gone(&mut self, cx: &mut Context<Self>) {
        self.panel_keys_by_click = false;
        if self.panel_keys.take().is_some() {
            self.sidebar_highlight = self.current;
            self.subtree_highlight = None;
            self.tab_highlight = None;
            cx.notify();
        }
    }

    fn set_panel_row(&mut self, p: PanelKeys, id: DocId, cx: &mut Context<Self>) {
        match p {
            PanelKeys::Sidebar => {
                self.sidebar_highlight = Some(id);
                // Its row in view (the list is virtual: off screen it isn't drawn).
                if let Some(i) = crate::sidebar::flat_rows(self, cx).iter().position(|r| r.0 == id) {
                    self.sidebar_list_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
            }
            PanelKeys::Subtree => {
                self.subtree_highlight = Some(id);
                self.remember_subtree_row(id);
                if let Some(root) = self.current
                    && let Some(i) = crate::subtree::flat_descendants(self.lib(cx), &self.sh(cx).subtree_collapsed, root).iter().position(|r| r.0 == id)
                {
                    self.subtree_list_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
            }
            PanelKeys::Tabs => self.tab_highlight = Some(id),
        }
        cx.notify();
    }

    /// gg (`last` false) or G: the highlight on the first or the last row,
    /// scrolled into view; on the outline, its first or last heading.
    fn panel_edge(&mut self, last: bool, cx: &mut Context<Self>) {
        // Far enough past either end to stop there, without overflowing.
        const FAR: i32 = 1 << 30;
        // From no highlight, a step lands on the first row: settle on it
        // first, so G still goes to the last.
        self.panel_step(0, cx);
        self.panel_step(if last { FAR } else { -FAR }, cx);
    }

    /// The right panel's keys on its outline (headings, not notes).
    fn on_outline(&self, p: PanelKeys) -> bool {
        p == PanelKeys::Subtree && self.subtree_outline
    }

    /// j / k: the highlight `dir` rows on, without opening; it stops at
    /// the first and the last row.
    fn panel_step(&mut self, dir: i32, cx: &mut Context<Self>) {
        // j / k in the tab bar: nothing (← → move along it).
        let Some(p) = self.panel_keys.filter(|&p| p != PanelKeys::Tabs) else { return };
        if self.on_outline(p) {
            return self.outline_step(dir, cx);
        }
        let rows = self.panel_rows(p, cx);
        if rows.is_empty() {
            return;
        }
        let at = self.panel_row(p).and_then(|id| rows.iter().position(|&r| r == id));
        let to = match at {
            // No row yet (after a click): the right panel's remembered one.
            None if p == PanelKeys::Subtree => self.subtree_start(&rows, cx).and_then(|id| rows.iter().position(|&r| r == id)).unwrap_or(0),
            None => 0,
            Some(i) => (i as i32 + dir).clamp(0, rows.len() as i32 - 1) as usize,
        };
        self.set_panel_row(p, rows[to], cx);
    }

    /// Return: the highlighted note opens, and the note has the keys.
    /// With no row highlighted in the right panel (the keys came by a
    /// click), Return only brings the ring onto the row j and k would
    /// land on, and the next Return opens it: nothing unmarked opens.
    fn panel_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panel_keys else { return };
        if self.on_outline(p) {
            if let Some(h) = self.outline_highlight {
                self.go_to_heading(h, window, cx);
            }
            return;
        }
        let Some(id) = self.panel_row(p) else {
            if p != PanelKeys::Subtree {
                return;
            }
            if !self.panel_rows(p, cx).is_empty() {
                // No row yet (Return first after a click): the ring on
                // the start row, as j and k put it. Nothing opens.
                self.panel_step(0, cx);
            } else if let Some(parent) = self.current {
                // A note with no children: the ring is on the +, so
                // Return adds one (named in its row).
                self.panel_keys_gone(cx);
                self.add_child_in_place(parent, crate::sidebar::Slot::Subtree, window, cx);
            }
            return;
        };
        if p == PanelKeys::Subtree {
            self.remember_subtree_row(id);
        }
        if p == PanelKeys::Tabs {
            self.panel_keys_gone(cx);
            if let Some(i) = self.tabs.tabs().iter().position(|t| t.id == id) {
                self.switch_tab(i, window, cx);
            }
            self.refocus_editor(window, cx);
            return;
        }
        self.panel_keys_gone(cx);
        self.open(id, window, cx);
        self.refocus_editor(window, cx);
    }

    /// h: fold the row; folded already, or with nothing under it, up to
    /// its parent (if that's in the panel). l: unfold it.
    fn panel_fold(&mut self, fold: bool, cx: &mut Context<Self>) {
        let Some(p) = self.panel_keys.filter(|&p| !self.on_outline(p)) else { return };
        if p == PanelKeys::Tabs {
            // ← h / → l: along the bar, stopping at the ends.
            let rows = self.panel_rows(p, cx);
            let at = self.tab_highlight.and_then(|id| rows.iter().position(|&r| r == id)).unwrap_or(0) as i32;
            let to = (at + if fold { -1 } else { 1 }).clamp(0, rows.len() as i32 - 1);
            if let Some(&id) = rows.get(to as usize) {
                self.set_panel_row(p, id, cx);
            }
            return;
        }
        let Some(id) = self.panel_row(p) else { return };
        let has_children = !self.lib(cx).children(id).is_empty();
        let folded = match p {
            PanelKeys::Sidebar => self.sh(cx).collapsed.contains(&id),
            PanelKeys::Subtree => self.sh(cx).subtree_collapsed.contains(&id),
            // Handled above: the bar has nothing to fold.
            PanelKeys::Tabs => return,
        };
        if fold && has_children && !folded || !fold && folded {
            match p {
                PanelKeys::Sidebar => self.toggle_collapsed(id, cx),
                PanelKeys::Subtree => self.toggle_subtree_folded(id, cx),
                PanelKeys::Tabs => {}
            }
        } else if fold
            && let Some(parent) = self.lib(cx).parent(id)
            && self.panel_rows(p, cx).contains(&parent)
        {
            self.set_panel_row(p, parent, cx);
        }
        cx.notify();
    }

    /// Space: the highlighted row folds if it's open, unfolds if folded.
    /// A row without children, the tab bar and the outline: nothing, and
    /// the highlight stays (unlike h, which goes up to the parent).
    fn panel_toggle_fold(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.panel_keys.filter(|&p| p != PanelKeys::Tabs && !self.on_outline(p)) else { return };
        let Some(id) = self.panel_row(p) else { return };
        if self.lib(cx).children(id).is_empty() {
            return;
        }
        match p {
            PanelKeys::Sidebar => self.toggle_collapsed(id, cx),
            PanelKeys::Subtree => self.toggle_subtree_folded(id, cx),
            PanelKeys::Tabs => return,
        }
        cx.notify();
    }

    /// ]n [n ]N [N in a panel: its highlight to that note, without
    /// opening, if the panel shows it.
    fn panel_sibling(&mut self, forward: bool, edge: bool, cx: &mut Context<Self>) {
        let Some(p) = self.panel_keys.filter(|&p| p != PanelKeys::Tabs && !self.on_outline(p)) else { return };
        let Some(id) = self.panel_row(p) else {
            self.panel_step(1, cx);
            return;
        };
        if let Some(to) = sibling(self.lib(cx), id, forward, edge)
            && self.panel_rows(p, cx).contains(&to)
        {
            self.set_panel_row(p, to, cx);
        }
    }

    /// ⇧F10: the highlighted row's menu, at its row.
    fn panel_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panel_keys.filter(|&p| !self.on_outline(p)) else { return };
        let Some(id) = self.panel_row(p) else { return };
        let at = self.panel_key_row.get().map_or(point(px(0.), px(0.)), |b| point(b.left() + px(12.), b.bottom()));
        let key = if p == PanelKeys::Tabs { RowKey::Tab(id) } else { RowKey::Doc(id, p.slot()) };
        crate::context_menu::open_row(self, key, at, window, cx);
    }

    /// x in the tab bar: the ringed tab closed (⌘⇧T reopens it), the ring
    /// on the tab that takes its place. Elsewhere, nothing.
    fn panel_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_keys != Some(PanelKeys::Tabs) || !self.tabs.closable() {
            return;
        }
        let Some(id) = self.tab_highlight else { return };
        let Some(i) = self.tabs.tabs().iter().position(|t| t.id == id) else { return };
        self.close_tab(i, window, cx);
        let ids: Vec<DocId> = self.tabs.tabs().iter().map(|t| t.id).collect();
        self.tab_highlight = ids.get(i.min(ids.len().saturating_sub(1))).copied();
        // Closing may hand the keys to the note: the bar keeps them.
        self.panel_keys = Some(PanelKeys::Tabs);
        window.focus(&self.panel_focus, cx);
        cx.notify();
    }

    /// Where the keys are now.
    fn place(&self, window: &Window, cx: &App) -> Place {
        if self.agent_open && self.agent_field.focus_handle(cx).is_focused(window) {
            return Place::Field;
        }
        match self.panel_with_keys(window) {
            Some(PanelKeys::Sidebar) => Place::Sidebar,
            Some(PanelKeys::Subtree) => Place::Subtree,
            Some(PanelKeys::Tabs) => Place::Tabs,
            None => Place::Note,
        }
    }

    /// The places that are open, left to right.
    fn places(&self) -> Vec<Place> {
        let mut v = Vec::new();
        if self.sidebar_open {
            v.push(Place::Sidebar);
        }
        v.push(Place::Note);
        if self.subtree_open {
            v.push(Place::Subtree);
        }
        if self.agent_open {
            v.push(Place::Field);
        }
        v
    }

    /// Ctrl+W h / l (`dir` −1 / 1, stopping at the ends) or w (`wrap`).
    /// The tab bar is above the note: h / l from it go as from the note,
    /// and w passes it between the sidebar and the note.
    fn focus_along(&mut self, dir: i32, wrap: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut places = self.places();
        let mut now = self.place(window, cx);
        if wrap {
            let at = places.iter().position(|&p| p == Place::Note).unwrap_or(0);
            places.insert(at, Place::Tabs);
        } else if now == Place::Tabs {
            now = Place::Note;
        }
        let i = places.iter().position(|&p| p == now).unwrap_or(0) as i32;
        let n = places.len() as i32;
        let to = if wrap { (i + dir).rem_euclid(n) } else { (i + dir).clamp(0, n - 1) };
        match places[to as usize] {
            Place::Sidebar => self.give_panel_keys(PanelKeys::Sidebar, window, cx),
            Place::Subtree => self.give_panel_keys(PanelKeys::Subtree, window, cx),
            Place::Tabs => self.give_panel_keys(PanelKeys::Tabs, window, cx),
            Place::Note => self.keys_to_note(window, cx),
            Place::Field => {
                self.panel_keys_gone(cx);
                let f = self.agent_field.focus_handle(cx);
                window.focus(&f, cx);
            }
        }
    }

    /// ⌥← ⌥→: the sidebar with the keys `by` points wider, kept as a drag
    /// keeps it. The right panel has no width of its own: nothing.
    fn panel_resize(&mut self, by: f32, cx: &mut Context<Self>) {
        if self.panel_keys != Some(PanelKeys::Sidebar) {
            return;
        }
        self.sidebar_width = (self.sidebar_width + by).clamp(crate::app::SIDEBAR_MIN_W, crate::app::SIDEBAR_MAX_W);
        crate::persistence::write_meta("sidebar.width", &format!("{}", self.sidebar_width));
        cx.notify();
    }

    /// The panel actions, on the window's root.
    pub(crate) fn panel_key_actions(div: Div, cx: &mut Context<Self>) -> Div {
        div.on_action(cx.listener(|ws, _: &PanelDown, _, cx| ws.panel_step(1, cx)))
            .on_action(cx.listener(|ws, _: &PanelFirst, _, cx| ws.panel_edge(false, cx)))
            .on_action(cx.listener(|ws, _: &PanelLast, _, cx| ws.panel_edge(true, cx)))
            .on_action(cx.listener(|ws, _: &PanelUp, _, cx| ws.panel_step(-1, cx)))
            .on_action(cx.listener(|ws, _: &PanelOpen, window, cx| ws.panel_open(window, cx)))
            .on_action(cx.listener(|ws, _: &PanelFold, _, cx| ws.panel_fold(true, cx)))
            .on_action(cx.listener(|ws, _: &PanelUnfold, _, cx| ws.panel_fold(false, cx)))
            .on_action(cx.listener(|ws, _: &PanelToggleFold, _, cx| ws.panel_toggle_fold(cx)))
            .on_action(cx.listener(|ws, _: &PanelMenu, window, cx| ws.panel_menu(window, cx)))
            .on_action(cx.listener(|ws, _: &PanelLeave, window, cx| ws.keys_to_note(window, cx)))
            .on_action(cx.listener(|ws, _: &PanelNextSibling, _, cx| ws.panel_sibling(true, false, cx)))
            .on_action(cx.listener(|ws, _: &PanelPrevSibling, _, cx| ws.panel_sibling(false, false, cx)))
            .on_action(cx.listener(|ws, _: &PanelLastSibling, _, cx| ws.panel_sibling(true, true, cx)))
            .on_action(cx.listener(|ws, _: &PanelFirstSibling, _, cx| ws.panel_sibling(false, true, cx)))
            .on_action(cx.listener(|ws, _: &PanelNarrower, _, cx| ws.panel_resize(-RESIZE_STEP, cx)))
            .on_action(cx.listener(|ws, _: &PanelWider, _, cx| ws.panel_resize(RESIZE_STEP, cx)))
            .on_action(cx.listener(|ws, _: &FocusLeft, window, cx| ws.focus_along(-1, false, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusRight, window, cx| ws.focus_along(1, false, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusNext, window, cx| ws.focus_along(1, true, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusUp, window, cx| ws.give_panel_keys(PanelKeys::Tabs, window, cx)))
            .on_action(cx.listener(|ws, _: &FocusDown, window, cx| {
                if ws.panel_keys == Some(PanelKeys::Tabs) {
                    ws.keys_to_note(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &PanelClose, window, cx| ws.panel_close(window, cx)))
    }
}
