//! Split panes (docs/design/windows.md §7): notes side by side in one
//! window.
//!
//! Only the focused pane's state lives in the `Workspace`'s fields, so the
//! code that reads `self.current`, `self.editor` or `self.tabs` keeps
//! working. The other panes are parked here, and swapped in only while
//! they're drawn or handle something of their own (`Workspace::swap_pane`).
//! Every per-pane field is in `Pane`, and `every_workspace_field_is_sorted`
//! fails if a new field isn't sorted into the pane's or the window's.
//!
//! The layout is a binary tree of left | right splits (Quiet's approach).

use super::{DocId, Editor, Workspace};
use crate::design::tooltip::Tipped;
use gpui::{Bounds, Entity, Pixels, Point, ScrollHandle};
use std::collections::HashMap;

pub type PaneId = u32;

/// A pane's own state, while another pane is focused.
pub struct Pane {
    pub current: Option<DocId>,
    pub synced_rev: u64,
    pub editor: Entity<Editor>,
    pub nav_history: Vec<DocId>,
    pub nav_cursor: usize,
    pub tabs: crate::tabs::Tabs,
    pub tabs_faded: std::collections::HashSet<DocId>,
    pub pending_tab: Option<DocId>,
    pub tab_scroll: ScrollHandle,
    pub tab_strip_w: std::rc::Rc<std::cell::Cell<f32>>,
    pub tab_view_key: std::cell::Cell<(usize, usize, i32)>,
    pub tab_hover: Option<usize>,
    pub crumb_w: std::rc::Rc<std::cell::Cell<f32>>,
    pub options_menu: Option<Point<Pixels>>,
    pub crumb_more: Option<Point<Pixels>>,
    pub view_line: bool,
    pub link_index_key: (u64, usize, Option<DocId>),
    pub pending_open_slug: Option<(String, crate::editor::LinkOpen)>,
    pub pending_backlink: Option<(DocId, learning_skills_core::BlockId)>,
    pub pending_nav: Option<bool>,
    pub pending_new_child: bool,
    pub pending_command: Option<(&'static str, Option<u32>)>,
    pub previous_tab: Option<DocId>,
}

impl Workspace {
    /// Swap the focused pane's state with `p`'s: what was focused is now
    /// in `p`, and `p`'s is in the Workspace.
    pub(crate) fn swap_pane(&mut self, p: &mut Pane) {
        use std::mem::swap;
        swap(&mut self.current, &mut p.current);
        swap(&mut self.synced_rev, &mut p.synced_rev);
        swap(&mut self.editor, &mut p.editor);
        swap(&mut self.nav_history, &mut p.nav_history);
        swap(&mut self.nav_cursor, &mut p.nav_cursor);
        swap(&mut self.tabs, &mut p.tabs);
        swap(&mut self.tabs_faded, &mut p.tabs_faded);
        swap(&mut self.pending_tab, &mut p.pending_tab);
        swap(&mut self.tab_scroll, &mut p.tab_scroll);
        swap(&mut self.tab_strip_w, &mut p.tab_strip_w);
        swap(&mut self.tab_view_key, &mut p.tab_view_key);
        swap(&mut self.tab_hover, &mut p.tab_hover);
        swap(&mut self.crumb_w, &mut p.crumb_w);
        swap(&mut self.options_menu, &mut p.options_menu);
        swap(&mut self.crumb_more, &mut p.crumb_more);
        swap(&mut self.view_line, &mut p.view_line);
        swap(&mut self.link_index_key, &mut p.link_index_key);
        swap(&mut self.pending_open_slug, &mut p.pending_open_slug);
        swap(&mut self.pending_backlink, &mut p.pending_backlink);
        swap(&mut self.pending_nav, &mut p.pending_nav);
        swap(&mut self.pending_new_child, &mut p.pending_new_child);
        swap(&mut self.pending_command, &mut p.pending_command);
        swap(&mut self.previous_tab, &mut p.previous_tab);
    }
}

impl Workspace {
    /// Pane `id`'s state into the Workspace's fields, the focused one's
    /// parked in its place. Nothing else happens (no save, no focus).
    fn bring_in(&mut self, id: PaneId) -> bool {
        if id == self.panes.focused {
            return true;
        }
        let Some(mut p) = self.panes.parked.remove(&id) else { return false };
        self.swap_pane(&mut p);
        let was = self.panes.focused;
        self.panes.parked.insert(was, p);
        self.panes.focused = id;
        true
    }

    /// `f` in the pane whose editor is `editor`, swapped in for the time
    /// it runs if it isn't the focused one. Nothing if no pane has it (a
    /// reply's editor, an editor from a closed pane).
    pub(crate) fn in_pane_of(&mut self, editor: gpui::EntityId, cx: &mut gpui::Context<Self>, f: impl FnOnce(&mut Self, &mut gpui::Context<Self>)) {
        if self.editor.entity_id() == editor {
            return f(self, cx);
        }
        let Some(id) = self.panes.parked.iter().find(|(_, p)| p.editor.entity_id() == editor).map(|(&id, _)| id) else { return };
        let was = self.panes.focused;
        self.bring_in(id);
        f(self, cx);
        self.bring_in(was);
    }

    /// Focus pane `id`: keys, menus, the top row's tabs and the sidebar's
    /// highlight follow it.
    pub(crate) fn focus_pane(&mut self, id: PaneId, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if id == self.panes.focused || !self.panes.parked.contains_key(&id) {
            return;
        }
        if self.renaming.is_some() || self.chat_renaming.is_some() || self.session_renaming.is_some() {
            self.commit_rename(window, cx);
        }
        self.finish_note(cx);
        self.flush_current(cx);
        self.bring_in(id);
        self.sidebar_highlight = self.current;
        self.refocus_editor(window, cx);
        self.save_session(cx);
        cx.notify();
    }

    /// A new pane showing `note`, not yet in the layout.
    pub(crate) fn new_pane(&mut self, note: DocId, cx: &mut gpui::Context<Self>) -> Pane {
        let doc = self.lib(cx).get(note).cloned().unwrap_or_default();
        let backlinks = super::shown_backlinks(self.lib(cx), Some(note));
        let editor = Self::new_editor(doc, cx);
        editor.update(cx, |ed, _| ed.backlinks = backlinks);
        let synced_rev = editor.read(cx).core.revision();
        Pane {
            current: Some(note),
            synced_rev,
            editor,
            nav_history: vec![note],
            nav_cursor: 0,
            tabs: crate::tabs::Tabs::new(Some(note)),
            tabs_faded: Default::default(),
            pending_tab: None,
            tab_scroll: ScrollHandle::new(),
            tab_strip_w: Default::default(),
            tab_view_key: Default::default(),
            tab_hover: None,
            crumb_w: Default::default(),
            options_menu: None,
            crumb_more: None,
            view_line: false,
            link_index_key: (0, 0, None),
            pending_open_slug: None,
            pending_backlink: None,
            pending_nav: None,
            pending_new_child: false,
            pending_command: None,
            previous_tab: None,
        }
    }

    /// Split the focused pane: `note` in a new pane on `side`, focused.
    pub(crate) fn split_with(&mut self, note: DocId, side: Side, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if !self.lib(cx).contains(note) {
            return;
        }
        let pane = self.new_pane(note, cx);
        let id = self.panes.new_id();
        let at = self.panes.focused;
        if !self.panes.layout.split(at, id, side) {
            return;
        }
        self.panes.parked.insert(id, pane);
        self.focus_pane(id, window, cx);
    }

    /// Pane `pane`'s tab strip as last drawn: its tab count, the strip's
    /// width, and how far it's scrolled.
    pub(crate) fn tab_strip_of(&self, pane: PaneId) -> (usize, f32, f32) {
        let (tabs, w, scroll) = if pane == self.panes.focused {
            (&self.tabs, &self.tab_strip_w, &self.tab_scroll)
        } else if let Some(p) = self.panes.parked.get(&pane) {
            (&p.tabs, &p.tab_strip_w, &p.tab_scroll)
        } else {
            return (0, 0., 0.);
        };
        (tabs.len(), w.get(), -f32::from(scroll.offset().x))
    }

    /// A tab let go on pane `to`'s tab row at `pos`: in at that gap.
    pub(crate) fn drop_tab_on_row(&mut self, d: super::TabDrag, to: PaneId, pos: gpui::Point<gpui::Pixels>, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let bar = self.drop_zones.tab_bars.borrow().iter().find(|(p, _)| *p == to).map(|(_, b)| *b);
        let Some(bar) = bar else { return };
        let at = crate::tree_drag::tab_gap_at(self, to, bar, pos);
        self.move_tab(d, to, Some(at), None, window, cx);
    }

    /// A tab let go on pane `to` itself at `pos`: its outer quarters split
    /// it (as for a sidebar note), its middle takes the tab, last.
    pub(crate) fn drop_tab_on_pane(&mut self, d: super::TabDrag, to: PaneId, pos: gpui::Point<gpui::Pixels>, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let b = self.drop_zones.panes.borrow().iter().find(|(p, _)| *p == to).map(|(_, b)| *b);
        let Some(b) = b else { return };
        let side = edge_side(f32::from(pos.x), f32::from(b.left()), f32::from(b.size.width));
        self.move_tab(d, to, None, side, window, cx);
    }

    /// Move tab `d` to pane `to`: at gap `at` of its row (None: last), or
    /// split off on `side`. In its own row it's only reordered. A pane
    /// left with no tabs goes. What was typed is saved first.
    fn move_tab(&mut self, d: super::TabDrag, to: PaneId, at: Option<usize>, side: Option<Side>, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let exists = |ws: &Self, p: PaneId| p == ws.panes.focused || ws.panes.parked.contains_key(&p);
        if !exists(self, d.pane) || !exists(self, to) {
            return;
        }
        let from = d.pane;
        self.focus_pane(from, window, cx);
        self.sync_tabs(cx);
        // The drag began on this tab; it must still be there.
        if self.tabs.tabs().get(d.index).map(|t| t.id) != Some(d.id) {
            return;
        }
        if to == from && side.is_none() {
            let Some(at) = at else { return };
            let i = self.tabs.move_to(d.index, at);
            self.switch_tab(i, window, cx);
            self.save_session(cx);
            cx.notify();
            return;
        }
        if to == from && self.tabs.len() == 1 {
            // Its only tab split off itself: nothing to leave behind.
            return;
        }
        let Some(tab) = self.tabs.take(d.index) else { return };
        let emptied = self.tabs.len() == 0;
        if !emptied {
            self.show_active_tab(window, cx);
        }
        self.focus_pane(to, window, cx);
        match side {
            Some(side) => {
                self.split_with(tab.id, side, window, cx);
                if self.current == Some(tab.id) && tab.history.get(tab.cursor) == Some(&tab.id) {
                    self.nav_history = tab.history;
                    self.nav_cursor = tab.cursor;
                    self.sync_tabs(cx);
                }
            }
            None => {
                self.sync_tabs(cx);
                let at = at.unwrap_or(self.tabs.len());
                let i = self.tabs.insert(tab, at);
                self.switch_tab(i, window, cx);
            }
        }
        if emptied && from != self.panes.focused {
            self.panes.parked.remove(&from);
            self.panes.layout.remove(from);
        }
        self.save_session(cx);
        cx.notify();
    }

    /// "Open to the Right": `note` in the pane to the right of the focused
    /// one, made if there's none.
    pub(crate) fn open_to_the_right(&mut self, note: DocId, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        match self.panes.layout.right_of(self.panes.focused) {
            Some(right) => {
                self.focus_pane(right, window, cx);
                self.open(note, window, cx);
            }
            None => self.split_with(note, Side::Right, window, cx),
        }
    }

    /// The × on pane `id`'s row, and "Close Pane": every tab in it goes,
    /// what was typed saved first; its neighbour takes the room. Nothing
    /// for the only pane.
    pub(crate) fn close_pane(&mut self, id: PaneId, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> bool {
        if self.panes.count() < 2 || !(id == self.panes.focused || self.panes.parked.contains_key(&id)) {
            return false;
        }
        self.focus_pane(id, window, cx);
        self.close_focused_pane(window, cx)
    }

    /// Close the focused pane (its last tab closed): its neighbour takes
    /// the room and the focus. `false` if it's the only pane.
    pub(crate) fn close_focused_pane(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> bool {
        let gone = self.panes.focused;
        let leaves = self.panes.layout.leaves();
        if leaves.len() < 2 {
            return false;
        }
        let i = leaves.iter().position(|&x| x == gone).unwrap_or(0);
        let next = if i > 0 { leaves[i - 1] } else { leaves[1] };
        self.finish_note(cx);
        self.flush_current(cx);
        self.bring_in(next);
        self.panes.parked.remove(&gone);
        self.panes.layout.remove(gone);
        self.sidebar_highlight = self.current;
        self.refocus_editor(window, cx);
        self.save_session(cx);
        cx.notify();
        true
    }

    /// Every parked pane here showing `cur` takes `core` (an edit made in
    /// another pane or window, windows.md §2); the focused pane too when
    /// `focused` is set.
    pub(crate) fn adopt_in_panes(&mut self, cur: DocId, core: &learning_skills_core::editor::Core, focused: bool, cx: &mut gpui::App) {
        if focused && self.current == Some(cur) {
            self.editor.update(cx, |ed, cx| ed.adopt(core, cx));
            self.synced_rev = core.revision();
        }
        for p in self.panes.parked.values_mut() {
            if p.current == Some(cur) {
                p.editor.update(cx, |ed, cx| ed.adopt(core, cx));
                p.synced_rev = core.revision();
            }
        }
    }

    /// The links a save kept as words (`say_unlinked`) leave every editor
    /// here showing their note, focused or not. One in step with the
    /// library stays so: the library has these words already, so nothing
    /// is saved again unless something typed there was still waiting.
    pub(crate) fn unlink_in_panes(&mut self, gone: &crate::persistence::Unlinked, cx: &mut gpui::App) {
        let panes = std::iter::once((self.current, &self.editor, &mut self.synced_rev)).chain(self.panes.parked.values_mut().map(|p| (p.current, &p.editor, &mut p.synced_rev)));
        for (cur, editor, synced_rev) in panes {
            let Some(cur) = cur else { continue };
            let in_step = editor.read(cx).core.revision() == *synced_rev;
            if editor.update(cx, |ed, cx| ed.links_kept_as_text(&|t| gone.has(cur, t), cx)) && in_step {
                *synced_rev = editor.read(cx).core.revision();
            }
        }
    }

    /// Before the AI changes the library (a tool's call, its Undo): what
    /// was typed in any pane of any window is in the library first, the
    /// call after it, as the focused pane's always was. The notes shown,
    /// as they are now, for `show_ai_edits`.
    pub(crate) fn save_before_ai(&mut self, cx: &mut gpui::Context<Self>) -> HashMap<DocId, learning_skills_core::Document> {
        let mut shown = self.save_panes(cx);
        let me = cx.entity_id();
        crate::shared::for_other_windows(cx, me, |ws, _, cx| shown.extend(ws.save_panes(cx)));
        shown.into_iter().filter_map(|id| Some((id, self.lib(cx).get(id)?.clone()))).collect()
    }

    /// Every pane's typing into the library (`save_current`), each in its
    /// own state; the notes they show.
    fn save_panes(&mut self, cx: &mut gpui::Context<Self>) -> Vec<DocId> {
        let was = self.panes.focused;
        let mut shown = Vec::new();
        for id in self.panes.layout.leaves() {
            if self.bring_in(id) {
                self.save_current(cx);
                shown.extend(self.current);
            }
        }
        self.bring_in(was);
        shown
    }

    /// After the AI changed the library: each note of `shown` (from
    /// `save_before_ai`) that's different now, in every pane of every
    /// window showing it. Now, not at the end of this update: a save
    /// handed on from before the call (`hand_to_other_windows`) must find
    /// every view with the AI's words already.
    ///
    /// First, links its save kept as words are said from the pane in
    /// front (`say_unlinked`): a pane shown again here saves, and would
    /// say them as its own note's, without the name.
    pub(crate) fn show_ai_edits(&mut self, shown: HashMap<DocId, learning_skills_core::Document>, cx: &mut gpui::Context<Self>) {
        self.say_unlinked(cx);
        let me = cx.entity_id();
        for (id, before) in shown {
            let Some(doc) = self.lib(cx).get(id).filter(|d| **d != before).cloned() else { continue };
            let mut core = self.show_ai_edit_in_panes(id, &doc, None, cx);
            crate::shared::for_other_windows(cx, me, |ws, _, cx| core = ws.show_ai_edit_in_panes(id, &doc, core.take(), cx));
        }
    }

    /// Note `cur` as the AI left it in the library (`doc`), in every
    /// editor here showing it: the first takes it as one undo step, its
    /// caret kept (`set_doc_as_edit`; nothing if it has it already), the
    /// others take that editor's `core` (`adopt`), so they stay in step
    /// and undo follows the body, as with an edit of your own. The core
    /// they share now, if any shows it. An editor with typing not saved
    /// is left as it is (`save_before_ai` saved it; none is expected).
    fn show_ai_edit_in_panes(&mut self, cur: DocId, doc: &learning_skills_core::Document, mut core: Option<learning_skills_core::editor::Core>, cx: &mut gpui::App) -> Option<learning_skills_core::editor::Core> {
        let panes = std::iter::once((self.current, &self.editor, &mut self.synced_rev)).chain(self.panes.parked.values_mut().map(|p| (p.current, &p.editor, &mut p.synced_rev)));
        for (shows, editor, synced_rev) in panes {
            if shows != Some(cur) || editor.read(cx).core.revision() != *synced_rev {
                continue;
            }
            match &core {
                Some(core) => editor.update(cx, |ed, cx| ed.adopt(core, cx)),
                None => {
                    editor.update(cx, |ed, cx| ed.set_doc_as_edit(doc.clone(), cx));
                    core = Some(editor.read(cx).core.clone());
                }
            }
            *synced_rev = editor.read(cx).core.revision();
        }
        core
    }

    /// Before a sync round: every pane's open note (`open_view`).
    pub(crate) fn open_views(&mut self, cx: &mut gpui::Context<Self>) -> Vec<(PaneId, crate::phone::OpenView)> {
        let was = self.panes.focused;
        let mut out = Vec::new();
        for id in self.panes.layout.leaves() {
            if self.bring_in(id) {
                out.push((id, self.open_view(cx)));
            }
        }
        self.bring_in(was);
        out
    }

    /// After a sync round: every pane reconciles its note
    /// (`reconcile_after_round`), each in its own state.
    pub(crate) fn reconcile_panes(
        &mut self,
        views: Vec<(PaneId, crate::phone::OpenView)>,
        from: &[(DocId, String)],
        done: &mut std::collections::HashSet<DocId>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let was = self.panes.focused;
        let mut merged = false;
        for (id, v) in views {
            if self.bring_in(id) {
                merged |= self.reconcile_after_round(v, from, done, cx);
            }
        }
        self.bring_in(was);
        merged
    }

    /// After the shared library changed: a pane showing a note that's
    /// gone (deleted in another window or pane) moves to the tab beside
    /// it, or to `next_after_gone`, so nothing is typed into a note that's no
    /// longer there.
    pub(crate) fn leave_gone_notes(&mut self, cx: &mut gpui::Context<Self>) {
        let was = self.panes.focused;
        for id in self.panes.layout.leaves() {
            if !self.bring_in(id) {
                continue;
            }
            let Some(cur) = self.current else { continue };
            if self.lib(cx).contains(cur) {
                continue;
            }
            let next = self.next_after_gone(cur, cx);
            self.sync_tabs(cx);
            match self.tabs.active_tab().cloned() {
                Some(beside) => (self.current, self.nav_history, self.nav_cursor) = (Some(beside.id), beside.history, beside.cursor),
                None => {
                    self.forget_gone_history(cx);
                    self.current = next;
                    if let Some(next) = next.filter(|n| self.nav_history.last() != Some(n)) {
                        self.nav_history.push(next);
                        self.nav_cursor = self.nav_history.len() - 1;
                    }
                }
            }
            self.show_current_or_first(cx);
            if let Some(now) = self.current {
                let i = self.tabs.open(now);
                self.tabs.activate(i);
            }
        }
        self.bring_in(was);
    }

    /// Whether a parked pane here shows `cur`.
    pub(crate) fn parked_show(&self, cur: DocId) -> bool {
        self.panes.parked.values().any(|p| p.current == Some(cur))
    }
}

/// Which side of a pane a new one goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The layout: panes, and left | right splits of them.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(PaneId),
    /// `a` on the left takes `ratio` of the width.
    Split { ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// Where a split is in the tree: left (false) or right (true) at each
/// level, from the root.
pub type Path = Vec<bool>;

/// The least a pane is wide, and the ratios a split keeps to.
pub const PANE_MIN_W: f32 = 320.;
pub const RATIO_MIN: f32 = 0.2;
pub const RATIO_MAX: f32 = 0.8;

impl Node {
    /// The panes, left to right.
    pub fn leaves(&self) -> Vec<PaneId> {
        match self {
            Node::Leaf(id) => vec![*id],
            Node::Split { a, b, .. } => {
                let mut v = a.leaves();
                v.extend(b.leaves());
                v
            }
        }
    }

    /// Pane `at` split: `new` beside it on `side`, half each.
    pub fn split(&mut self, at: PaneId, new: PaneId, side: Side) -> bool {
        match self {
            Node::Leaf(id) if *id == at => {
                let (a, b) = match side {
                    Side::Left => (Node::Leaf(new), Node::Leaf(at)),
                    Side::Right => (Node::Leaf(at), Node::Leaf(new)),
                };
                *self = Node::Split { ratio: 0.5, a: Box::new(a), b: Box::new(b) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.split(at, new, side) || b.split(at, new, side),
        }
    }

    /// Pane `id` gone: its sibling takes the parent's place. The last
    /// pane is never removed.
    pub fn remove(&mut self, id: PaneId) -> bool {
        let Node::Split { a, b, .. } = self else { return false };
        if **a == Node::Leaf(id) {
            *self = (**b).clone();
            return true;
        }
        if **b == Node::Leaf(id) {
            *self = (**a).clone();
            return true;
        }
        a.remove(id) || b.remove(id)
    }

    /// The pane to the right of `id`, if any.
    pub fn right_of(&self, id: PaneId) -> Option<PaneId> {
        let l = self.leaves();
        let i = l.iter().position(|&x| x == id)?;
        l.get(i + 1).copied()
    }

    /// The split at `path`'s ratio, to change it.
    pub fn ratio_at(&mut self, path: &[bool]) -> Option<&mut f32> {
        match (self, path.split_first()) {
            (Node::Split { ratio, .. }, None) => Some(ratio),
            (Node::Split { a, b, .. }, Some((&right, rest))) => if right { b } else { a }.ratio_at(rest),
            (Node::Leaf(_), _) => None,
        }
    }
}

/// A divider at pointer `x`, over a split `left` to `left + width` wide:
/// its ratio, kept to 0.2–0.8 and to `PANE_MIN_W` a side. A split too
/// narrow for two minimum panes stays at half: the window doesn't widen.
pub fn drag_ratio(x: f32, left: f32, width: f32) -> f32 {
    if width <= 0. {
        return 0.5;
    }
    let lo = RATIO_MIN.max(PANE_MIN_W / width);
    let hi = RATIO_MAX.min(1. - PANE_MIN_W / width);
    if lo > hi {
        return 0.5;
    }
    ((x - left) / width).clamp(lo, hi)
}

/// The window's panes.
pub struct Panes {
    pub layout: Node,
    pub focused: PaneId,
    /// Every pane but the focused one.
    pub parked: HashMap<PaneId, Pane>,
    next: PaneId,
    /// A divider being dragged: its split's path.
    pub drag: Option<Path>,
    /// Each split's bounds as last drawn, for the divider drag.
    pub split_bounds: std::rc::Rc<std::cell::RefCell<HashMap<Path, Bounds<Pixels>>>>,
}

impl Default for Panes {
    fn default() -> Self {
        Self { layout: Node::Leaf(0), focused: 0, parked: HashMap::new(), next: 1, drag: None, split_bounds: Default::default() }
    }
}

impl Panes {
    pub fn count(&self) -> usize {
        self.layout.leaves().len()
    }

    /// The layout and focus brought back (`app_windows`); new panes get
    /// ids past theirs.
    pub(crate) fn restore(&mut self, layout: Node, focused: PaneId) {
        self.next = layout.leaves().into_iter().max().map_or(0, |m| m + 1).max(self.next);
        self.layout = layout;
        self.focused = focused;
    }

    pub fn new_id(&mut self) -> PaneId {
        let id = self.next;
        self.next += 1;
        id
    }
}

/// A note dragged over a pane, at window x `x`: the side a drop would
/// split off, in the outer quarter of its width; `None` in the middle
/// (a new tab there).
pub(crate) fn edge_side(x: f32, left: f32, width: f32) -> Option<Side> {
    let edge = width / 4.;
    if x < left + edge {
        Some(Side::Left)
    } else if x > left + width - edge {
        Some(Side::Right)
    } else {
        None
    }
}

/// The editor area: every pane, side by side, each with its view header
/// (`header`) and editor.
pub(crate) fn render_area(ws: &mut Workspace, header: bool, cx: &mut gpui::Context<Workspace>) -> gpui::AnyElement {
    let layout = ws.panes.layout.clone();
    render_node(ws, &layout, Vec::new(), header, cx)
}

/// While a divider drags: over the whole window, so the pointer is
/// followed wherever it goes, the resize cursor stays, and a release
/// anywhere ends the drag.
pub(crate) fn drag_overlay(ws: &Workspace, cx: &mut gpui::Context<Workspace>) -> Option<gpui::AnyElement> {
    use gpui::prelude::*;
    ws.panes.drag.as_ref()?;
    Some(
            gpui::div()
                .absolute()
                .inset_0()
                .cursor(gpui::CursorStyle::ResizeLeftRight)
                .on_mouse_move(cx.listener(|ws, ev: &gpui::MouseMoveEvent, _, cx| {
                    let Some(path) = ws.panes.drag.clone() else { return };
                    let Some(b) = ws.panes.split_bounds.borrow().get(&path).copied() else { return };
                    let r = drag_ratio(f32::from(ev.position.x), f32::from(b.origin.x), f32::from(b.size.width));
                    if let Some(ratio) = ws.panes.layout.ratio_at(&path) {
                        *ratio = r;
                    }
                    cx.notify();
                }))
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(|ws, _, _, cx| {
                        ws.panes.drag = None;
                        cx.notify();
                    }),
                )
                .into_any_element(),
    )
}

fn render_node(ws: &mut Workspace, node: &Node, path: Path, header: bool, cx: &mut gpui::Context<Workspace>) -> gpui::AnyElement {
    use gpui::prelude::*;
    match node {
        Node::Leaf(id) => pane_column(ws, *id, header, cx),
        Node::Split { ratio, a, b } => {
            let mut left = path.clone();
            left.push(false);
            let mut right = path.clone();
            right.push(true);
            let a = render_node(ws, a, left, header, cx);
            let b = render_node(ws, b, right, header, cx);
            let bounds = ws.panes.split_bounds.clone();
            let key = path.clone();
            gpui::div()
                .relative()
                .size_full()
                .flex()
                .child(gpui::div().h_full().min_w_0().w(gpui::relative(*ratio)).flex_none().flex().child(a))
                .child(divider(path, cx))
                .child(gpui::div().h_full().min_w_0().flex_1().flex().child(b))
                // Where this split is, for the divider drag.
                .child(
                    gpui::canvas(move |b, _, _| bounds.borrow_mut().insert(key, b), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
                .into_any_element()
        }
    }
}

/// The 1px line between two panes, in a 7pt grab strip: a drag resizes,
/// a double-click sets it back to half.
fn divider(path: Path, cx: &mut gpui::Context<Workspace>) -> gpui::AnyElement {
    use gpui::prelude::*;
    let id = path.iter().fold(1usize, |h, &r| h * 2 + r as usize);
    gpui::div()
        .id(("pane-divider", id))
        .debug_selector(move || format!("pane-divider-{id}"))
        .flex_none()
        .w(gpui::px(7.))
        .h_full()
        .flex()
        .justify_center()
        .cursor(gpui::CursorStyle::ResizeLeftRight)
        .child(gpui::div().w(gpui::px(1.)).h_full().bg(crate::design::color::border()))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count == 2 {
                    if let Some(r) = ws.panes.layout.ratio_at(&path) {
                        *r = 0.5;
                    }
                    ws.panes.drag = None;
                } else {
                    ws.panes.drag = Some(path.clone());
                }
                cx.notify();
            }),
        )
        .into_any_element()
}

/// One pane: its view header and editor, drawn with its own state. A
/// press in a pane that isn't focused focuses it first, so the press
/// acts on that pane.
fn pane_column(ws: &mut Workspace, id: PaneId, header: bool, cx: &mut gpui::Context<Workspace>) -> gpui::AnyElement {
    use gpui::prelude::*;
    let focused = id == ws.panes.focused;
    let was = ws.panes.focused;
    if !focused && !ws.bring_in(id) {
        return gpui::div().into_any_element();
    }
    let several = ws.panes.count() > 1;
    let column = gpui::div()
        .id(("pane", id as usize))
        .debug_selector(move || format!("pane-{id}"))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .when(header, |d| d.child(super::editor_header(ws, cx)))
        .child(
            // The editor scrolls itself (its list).
            gpui::div()
                .id("editor-scroll-wrap")
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(ws.editor.clone()),
        )
        // Where it is, for a note dragged onto it (`tree_drag`), and for
        // its tab strip in the title row (drawn again if it moved).
        .child({
            let panes = ws.drop_zones.panes.clone();
            let strips = ws.title_strips.clone();
            gpui::canvas(
                move |b, window, _| {
                    panes.borrow_mut().push((id, b));
                    if strips.set_pane(id, b) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        })
        .when(several && !focused, |d| {
            d.capture_any_mouse_down(cx.listener(move |ws, _, window, cx| ws.focus_pane(id, window, cx)))
        })
        // A tab let go here: its edges split, its middle takes it.
        .on_drop(cx.listener(move |_, d: &super::TabDrag, window, cx| {
            let at = window.mouse_position();
            let d = *d;
            cx.defer_in(window, move |ws, window, cx| ws.drop_tab_on_pane(d, id, at, window, cx));
        }))
        .into_any_element();
    if !focused {
        ws.bring_in(was);
    }
    column
}

/// Where the panes and the title row's tab area were last drawn: each
/// group's tab strip sits in the title row above its own column.
#[derive(Default)]
pub(crate) struct StripGeom {
    panes: std::cell::RefCell<Vec<(PaneId, gpui::Bounds<gpui::Pixels>)>>,
    area: std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>,
}

impl StripGeom {
    /// Pane `id` drawn at `b`: whether that's new (the strips then move).
    pub(crate) fn set_pane(&self, id: PaneId, b: gpui::Bounds<gpui::Pixels>) -> bool {
        let mut panes = self.panes.borrow_mut();
        match panes.iter_mut().find(|(p, _)| *p == id) {
            Some((_, old)) if *old == b => false,
            Some((_, old)) => {
                *old = b;
                true
            }
            None => {
                panes.push((id, b));
                true
            }
        }
    }

    /// The tab area drawn at `b`: whether that's new.
    pub(crate) fn set_area(&self, b: gpui::Bounds<gpui::Pixels>) -> bool {
        let new = self.area.get() != Some(b);
        self.area.set(Some(b));
        new
    }

    /// Pane `id`'s strip, from the tab area's left edge: its x and width.
    /// Inside the area: the first starts after the sidebar toggle, and the
    /// last ends before the toggles on the right.
    fn strip(&self, id: PaneId) -> Option<(f32, f32)> {
        let area = self.area.get()?;
        let b = self.panes.borrow().iter().find(|(p, _)| *p == id).map(|(_, b)| *b)?;
        let left = b.left().max(area.left());
        let w = f32::from(b.right().min(area.right()) - left);
        (w > 0.).then(|| (f32::from(left - area.left()), w))
    }
}

/// Two or more groups: each one's tabs in the one title row, above its own
/// column, with its + and × at the right end, and the dividers run up to
/// the top. Each is drawn with its pane's state swapped in.
pub(crate) fn title_strips(ws: &mut Workspace, cx: &mut gpui::Context<Workspace>) -> Vec<gpui::AnyElement> {
    use gpui::prelude::*;
    let leaves = ws.panes.layout.leaves();
    if leaves.len() < 2 {
        return Vec::new();
    }
    let was = ws.panes.focused;
    let mut out = Vec::new();
    for (n, &id) in leaves.iter().enumerate() {
        let Some((x, w)) = ws.title_strips.strip(id) else { continue };
        if !ws.bring_in(id) {
            continue;
        }
        out.push(
            gpui::div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(gpui::px(x))
                .w(gpui::px(w))
                .child(pane_tab_strip(ws, id, id == was, cx))
                .into_any_element(),
        );
        // The divider's line, up to the window's top (it's 7pt wide,
        // its line in the middle).
        if n + 1 < leaves.len() {
            out.push(
                gpui::div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::px(x + w + 3.))
                    .w(gpui::px(1.))
                    .bg(crate::design::color::border())
                    .into_any_element(),
            );
        }
    }
    ws.bring_in(was);
    out
}

/// Pane `id`'s tab strip (its state in the Workspace's fields): its tabs,
/// as the title bar's, then its ×.
fn pane_tab_strip(ws: &Workspace, id: PaneId, focused: bool, cx: &mut gpui::Context<Workspace>) -> gpui::AnyElement {
    use crate::ui::TitleBarExt as _;
    use gpui::prelude::*;
    let close = gpui::div()
        .id(("pane-close", id as usize))
        .debug_selector(move || format!("pane-close-{id}"))
        .flex_none()
        .size(gpui::px(24.))
        .mb(gpui::px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(gpui::px(crate::design::shape::radius()))
        .cursor_pointer()
        .no_drag()
        .hover(|d| d.bg(crate::design::color::hover_on_page()))
        .child(crate::design::icon("x", 14., crate::design::color::muted_foreground()))
        .tip("Close Pane", None)
        .on_click(cx.listener(move |ws, _, window, cx| {
            cx.stop_propagation();
            ws.close_pane(id, window, cx);
        }));
    gpui::div()
        .id(("pane-tabs", id as usize))
        .debug_selector(move || format!("pane-tabs-{id}"))
        .relative()
        .size_full()
        .flex()
        .items_end()
        .px(gpui::px(super::TAB_AREA_PAD))
        .child(super::tab_row(ws, id, true, focused, cx))
        .child(close)
        .child(crate::tree_drag::measure_tab_bar(&ws.drop_zones, id))
        .on_drop(cx.listener(move |_, d: &super::TabDrag, window, cx| {
            cx.stop_propagation();
            let at = window.mouse_position();
            let d = *d;
            cx.defer_in(window, move |ws, window, cx| ws.drop_tab_on_row(d, id, at, window, cx));
        }))
        .into_any_element()
}

#[cfg(test)]
#[path = "panes_tests.rs"]
mod tests;
