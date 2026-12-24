//! Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT
//!
//! Vim mode, the window's side: keys become `VimKey`s for the state
//! machine in Core (`learning_skills_core::editor::vim`), and what needs
//! the layout happens here: `j` / `k` by laid-out rows keeping the column,
//! half a screen, the block caret's place, the badge.
//!
//! Outside Insert the editor's key context is "EditorVim": only the ⌘
//! shortcuts and Vim's own Ctrl keys are bound there (so macOS's ⌃D
//! doesn't delete), every other key comes to `vim_key_down`, and there's
//! no input handler, so letters are commands, never text.

use super::{Editor, EditorEvent};
use crate::design::color;
use gpui::*;
use learning_skills_core::editor::vim::{Mode, Outcome, Place, ViewCmd, VimKey};
use learning_skills_core::{Pos, Sel};

actions!(vim, [ToggleVim, CtrlR, CtrlD, CtrlU, CtrlE, CtrlY, CtrlO, CtrlI]);

/// The setting, in the library's meta table: "1" on.
pub const META_KEY: &str = "vim.on";

/// The key context outside Insert.
pub const CONTEXT: &str = "EditorVim";

/// How long the toast after ⌘⇧J stays.
const TOAST: std::time::Duration = std::time::Duration::from_millis(1500);

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-shift-j", ToggleVim, None)]);
    let v = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-r", CtrlR, v),
        KeyBinding::new("ctrl-d", CtrlD, v),
        KeyBinding::new("ctrl-u", CtrlU, v),
        KeyBinding::new("ctrl-e", CtrlE, v),
        KeyBinding::new("ctrl-y", CtrlY, v),
        KeyBinding::new("ctrl-o", CtrlO, v),
        KeyBinding::new("ctrl-i", CtrlI, v),
    ]);
}

/// A scroll by keys, for the cursor after the next layout.
pub(super) struct Scrolled {
    down: bool,
    /// The cursor's column (window coordinates).
    goal: f32,
    /// Half a page: where the cursor's row was, and how far to go.
    page: Option<(Pixels, Pixels)>,
}

impl Editor {
    /// Outside Insert (and Vim on, a note, not a reply): keys are Vim's.
    pub(super) fn vim_commands(&self) -> bool {
        self.vim.on && !self.read_only && self.vim.mode != Mode::Insert
    }

    /// Vim mode on or off (⌘⇧J, or the saved setting at start). On, it
    /// starts in Normal.
    pub fn set_vim(&mut self, on: bool, toast: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.vim.on = on;
        self.vim.reset(&mut self.core);
        self.target_x = None;
        if toast {
            self.show_notice_for(if on { "Vim mode on" } else { "Vim mode off" }.into(), TOAST, cx);
        }
        cx.notify();
    }

    /// A key down. Only outside Insert, with the note's focus, and not
    /// ⌘ / ⌥ / fn keys (those stay the app's), nor while a composition,
    /// a menu or a popover is open.
    pub(super) fn vim_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_key_down(ev, window, cx) {
            cx.stop_propagation();
            return;
        }
        if !self.vim_commands() || !self.focus.is_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        if m.platform || m.alt || m.function || self.marked.is_some() || self.lang_edit.is_some() || self.spell.menu.is_some() {
            return;
        }
        let Some(key) = to_vim_key(ks) else { return };
        cx.stop_propagation();
        self.run_vim(key, window, cx);
    }

    /// One key through the state machine, and what it asks of the view.
    pub(super) fn run_vim(&mut self, key: VimKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_vim_key(&key, window, cx) {
            return;
        }
        self.marked = None;
        self.at_row_end = None;
        // `p` puts what another app copied, if that's newer.
        if self.vim.mode != Mode::Insert && matches!(key.ch, Some('p' | 'P')) && !key.ctrl {
            self.vim.sync_clipboard(cx.read_from_clipboard().and_then(|c| c.text()));
        }
        let before = self.vim.cursor(&self.core);
        let was_visual = self.vim.is_visual();
        let sel_before = self.core.sel;
        let out: Outcome = self.vim.handle_key(&mut self.core, key);
        // A selection a key changed, began or ended is no longer the
        // mouse's: no bar following it key by key (owner on 932).
        if !was_visual || !self.vim.is_visual() || self.core.sel != sel_before {
            self.format_bar.mouse_made = false;
        }
        self.vim_outcome(out, cx);
        // The 10 lines only when the key moved the cursor: a count, an
        // edit in place or a scroll (⌃D's cursor moves at the next layout)
        // leaves the view where it is.
        self.reveal_scrolloff &= self.vim.cursor(&self.core) != before;
        // The leader waits for its next key; past that, it gives up.
        if let Some(step) = self.vim.leader_waiting() {
            cx.spawn(async move |ed, cx| {
                cx.background_executor().timer(learning_skills_core::editor::vim::LEADER_TIMEOUT).await;
                let _ = ed.update(cx, |ed, cx| {
                    let out = ed.vim.expire_leader(&mut ed.core, step);
                    if out.consumed {
                        ed.vim_outcome(out, cx);
                    }
                });
            })
            .detach();
        }
    }

    /// What a Vim key (or the leader's wait running out) asks of the view.
    fn vim_outcome(&mut self, out: Outcome, cx: &mut Context<Self>) {
        if let Some(text) = out.clipboard.filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(crate::reply_pictures::for_copy(text)));
        }
        let (mut reveal, scrolloff) = (true, self.vim.mode != Mode::Insert);
        match out.view {
            Some(ViewCmd::Rows { count, down }) => self.vim_rows(count, down),
            Some(ViewCmd::HalfPage { down }) => self.vim_half_page(down, false),
            Some(ViewCmd::Page { down }) => self.vim_half_page(down, true),
            Some(ViewCmd::FollowLink { notes_only }) => {
                reveal = false;
                self.follow_link_at_cursor(notes_only, cx);
            }
            Some(ViewCmd::ScrollLines { count, down }) => {
                self.vim_scroll_lines(count, down);
                (reveal, self.reveal) = (false, None);
            }
            Some(ViewCmd::History { forward }) => cx.emit(EditorEvent::History { forward }),
            Some(ViewCmd::NewChild) => cx.emit(EditorEvent::NewChild),
            Some(ViewCmd::CopyBlockLink) => {
                // The caret is Vim's cursor; the link is for its block.
                if let Some(pos) = self.vim.cursor(&self.core) {
                    self.core.sel = Some(learning_skills_core::editor::Sel::caret(pos));
                }
                self.copy_block_link(cx);
            }
            Some(ViewCmd::Run { id, arg }) => cx.emit(EditorEvent::Run { id, arg }),
            Some(ViewCmd::Sibling { forward, edge }) => cx.emit(EditorEvent::Sibling { forward, edge }),
            // These place the view themselves: keeping the caret a margin
            // from the edge would undo `zt` / `zb`.
            Some(ViewCmd::ScrollCursor(place)) => reveal = !self.vim_scroll_cursor(place),
            Some(ViewCmd::ScreenRow(place)) => reveal = !self.vim_screen_row(place),
            None => {
                self.target_x = self.vim.at_line_end.then_some(1e6);
            }
        }
        if reveal {
            self.reveal = Some(0);
            self.reveal_scrolloff = scrolloff;
        }
        cx.notify();
    }

    /// `j` / `k`: `count` laid-out rows down or up, across blocks, at the
    /// column kept in `target_x` (after `$`: the rows' ends).
    fn vim_rows(&mut self, count: usize, down: bool) {
        let Some(mut cur) = self.vim.cursor(&self.core) else { return };
        let goal = self.target_x.unwrap_or_else(|| {
            self.text_cache
                .borrow()
                .get(&cur.block)
                .map_or(0., |l| f32::from(l.caret_position(cur.offset, false).x))
        });
        for _ in 0..count.min(10_000) {
            match self.row_step(cur, goal, down) {
                Some(p) => cur = p,
                None => break,
            }
        }
        self.vim.set_cursor(&mut self.core, cur);
        self.target_x = Some(goal);
    }

    /// One laid-out row from `p`, at x `goal` (window coordinates): in its
    /// block, else the next block's first row (or the one before's last).
    fn row_step(&self, p: Pos, goal: f32, down: bool) -> Option<Pos> {
        let blocks = &self.core.doc.blocks;
        let bi = blocks.iter().position(|b| b.id == p.block)?;
        let cache = self.text_cache.borrow();
        if let Some(l) = cache.get(&p.block)
            && let Some(r) = l.row_for_caret(p.offset, false)
        {
            let to = if down { r + 1 } else { r.wrapping_sub(1) };
            if to < l.rows.len() {
                return Some(Pos { block: p.block, offset: Self::on_row(l, to, goal, &blocks[bi].text.text) });
            }
        }
        let nb = if down { bi + 1 } else { bi.checked_sub(1)? };
        let b = blocks.get(nb)?;
        let offset = match cache.get(&b.id) {
            Some(l) if !l.rows.is_empty() => {
                let to = if down { 0 } else { l.rows.len() - 1 };
                Self::on_row(l, to, goal, &b.text.text)
            }
            // Not laid out (off screen, a picture): its start, or for `k`
            // the start of its last line.
            _ if down => 0,
            _ => b.text.text.rfind('\n').map_or(0, |i| i + 1),
        };
        Some(Pos { block: b.id, offset })
    }

    /// The offset at x `goal` on row `ri` of a layout: on a character of
    /// the row (not the wrap point after it, which is the next row's).
    fn on_row(l: &super::text::TextLayout, ri: usize, goal: f32, text: &str) -> usize {
        let row = &l.rows[ri];
        let probe = point(px(goal), l.bounds.top() + row.y + row.h / 2.);
        let o = l.index_for(probe).min(text.len());
        let end = row.range.end.min(text.len());
        if o >= end && end > row.range.start && ri + 1 < l.rows.len() {
            text.floor_char_boundary(end - 1)
        } else {
            text.floor_char_boundary(o)
        }
    }

    /// The cursor's box in the last layout (window coordinates).
    pub(super) fn vim_cursor_box(&self) -> Option<Bounds<Pixels>> {
        let p = self.vim.cursor(&self.core)?;
        if let Some(l) = self.text_cache.borrow().get(&p.block) {
            return Some(Bounds::new(l.caret_position(p.offset, false), size(px(2.), l.line_height)));
        }
        self.images.boxes.borrow().get(&p.block).copied()
    }

    /// `zz` `zt` `zb`: scroll so the cursor's row is in the middle, at the
    /// top, at the bottom. `false` if it isn't laid out (then it's only
    /// brought into view).
    fn vim_scroll_cursor(&mut self, place: Place) -> bool {
        let view = self.list.viewport_bounds();
        let Some(b) = self.vim_cursor_box().filter(|_| view.size.height > px(0.)) else { return false };
        let d = match place {
            Place::Top => b.top() - view.top(),
            Place::Middle => b.center().y - view.center().y,
            Place::Bottom => b.bottom() - view.bottom(),
        };
        self.scroll_list_by(d);
        true
    }

    /// `H` `M` `L`: the cursor to the row at the top, middle or bottom of
    /// the window, at its start.
    fn vim_screen_row(&mut self, place: Place) -> bool {
        let view = self.list.viewport_bounds();
        if view.size.height <= px(0.) {
            return false;
        }
        let inset = px(12.);
        let y = match place {
            Place::Top => view.top() + inset,
            Place::Middle => view.center().y,
            Place::Bottom => view.bottom() - inset,
        };
        let Some((pos, _)) = self.hit(point(view.left(), y)) else { return false };
        self.vim.set_cursor(&mut self.core, pos);
        self.target_x = None;
        true
    }

    /// `ctrl-d` / `ctrl-u`: half a screen down or up, the cursor the same
    /// way (and kept in view): on the screen it stays about where it is,
    /// at the note's end it goes on alone. `full`: `ctrl-f` / `ctrl-b`, a
    /// whole screen less two lines, as in Vim.
    fn vim_half_page(&mut self, down: bool, full: bool) {
        let view = self.list.viewport_bounds();
        let half = if full { (view.size.height - px(2. * body_line())).max(view.size.height / 2.) } else { view.size.height / 2. };
        if half <= px(0.) {
            return;
        }
        let by = if down { half } else { -half };
        let cursor = self.vim_cursor_box().filter(|b| in_view(*b, view));
        self.scroll_list_by(by);
        match cursor {
            // Placed by the layout, not row by row: a long table is one
            // block to `vim_rows`, and would be leapt over.
            Some(b) => {
                let goal = self.target_x.unwrap_or(b.left().into());
                // A page still waiting for its layout (the key held down):
                // both count, from where the cursor was before the first.
                let page = self.vim_scrolled.take().and_then(|s| s.page).map_or((b.top(), by), |(was, first)| (was, first + by));
                self.vim_scrolled = Some(Scrolled { down, goal, page: Some(page) });
            }
            None => self.vim_rows((f32::from(half) / 24.).round().max(1.) as usize, down),
        }
    }

    /// `ctrl-e` / `ctrl-y`: the text `count` lines up or down. The cursor is
    /// looked at after the layout (`vim_after_scroll`): only then is it
    /// known how far the note went, at its end not at all.
    fn vim_scroll_lines(&mut self, count: usize, down: bool) {
        let d = px(body_line() * count.min(10_000) as f32);
        let goal = self.target_x.or_else(|| self.vim_cursor_box().map(|b| b.left().into())).unwrap_or(0.);
        self.scroll_list_by(if down { d } else { -d });
        // A half page still waiting for its layout isn't lost.
        let page = self.vim_scrolled.take().and_then(|s| s.page);
        self.vim_scrolled = Some(Scrolled { down, goal, page });
    }

    /// After the layout that follows a scroll by keys. Lines: a cursor that
    /// left the window goes to the first row still in it (the last one,
    /// going up). Half a page: it goes as far as the page was to go. In its
    /// column, both.
    pub(super) fn vim_after_scroll(&mut self, window: &mut Window) {
        let Some(Scrolled { down, goal, page }) = self.vim_scrolled.take() else { return };
        let view = self.list.viewport_bounds();
        if !self.vim_commands() {
            return;
        }
        let now = self.vim_cursor_box();
        let (top, bottom) = (view.top() + px(1.), view.bottom() - px(1.));
        let (y, inward) = match page {
            None if now.is_some_and(|b| in_view(b, view)) => return,
            None => (if down { top } else { bottom }, down),
            Some((was, by)) => {
                // Not laid out any more: the note went all the way.
                let y = now.map_or(was, |b| b.top() + by) + px(body_line() / 2.);
                (y.clamp(top, bottom), y < view.center().y)
            }
        };
        let Some(pos) = self.vim_row_near(y, inward, goal) else { return };
        self.vim.set_cursor(&mut self.core, pos);
        self.target_x = Some(goal);
        window.request_animation_frame();
    }

    /// The place at x `goal` on the row at `y`, or if that's cut off by the
    /// window's edge, on the first whole one from there, down or up.
    fn vim_row_near(&self, mut y: Pixels, down: bool, goal: f32) -> Option<Pos> {
        let view = self.list.viewport_bounds();
        while y > view.top() && y < view.bottom() {
            let (mut pos, at_end) = self.hit(point(px(goal), y))?;
            let row = match self.text_cache.borrow().get(&pos.block) {
                Some(l) => Bounds::new(l.caret_position(pos.offset, at_end), size(px(2.), l.line_height)),
                None => self.images.boxes.borrow().get(&pos.block).copied().unwrap_or_default(),
            };
            if in_view(row, view) {
                // On a character of this row, not the next one's first.
                if at_end && let Some((_, t)) = self.block_text(pos.block) {
                    pos.offset = t.floor_char_boundary(pos.offset.saturating_sub(1));
                }
                // Visual goes over a table as one: its cells have none.
                if self.vim.is_visual() && let Some(c) = self.core.cell_at(pos.block) {
                    pos = Pos { block: self.core.doc.blocks[c.table].id, offset: 0 };
                }
                return Some(pos);
            }
            // Cut off by the edge, or the space between two blocks.
            y = if down { (y + px(4.)).max(row.bottom() + px(1.)) } else { (y - px(4.)).min(row.top() - px(1.)) };
        }
        None
    }

    /// The badge: NORMAL, INSERT, VISUAL, and the keys pending.
    pub(super) fn vim_badge(&self, viewport: Option<Bounds<Pixels>>) -> Option<AnyElement> {
        if !self.vim.on || self.read_only {
            return None;
        }
        let v = viewport?;
        let text = self.vim.badge();
        let w = px(8. + 7.2 * text.chars().count() as f32);
        Some(
            deferred(
                anchored().position(point(v.right() - w - px(20.), v.bottom() - px(34.))).child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(crate::design::shape::radius_small()))
                        .bg(color::muted())
                        .text_size(px(crate::design::shape::ui_caption()))
                        .font_family(crate::fonts::mono())
                        .text_color(color::muted_foreground())
                        .child(text),
                ),
            )
            .into_any_element(),
        )
    }

    /// The caret moved by the mouse: in Insert a new undo step starts
    /// there; otherwise Normal on the character, or Visual over a drag.
    pub(super) fn vim_mouse(&mut self) {
        if !self.vim.on || self.read_only {
            return;
        }
        if self.vim.mode == Mode::Insert {
            self.vim.insert_moved(&mut self.core);
        } else {
            self.vim.from_selection(&mut self.core);
            self.target_x = None;
        }
    }

    /// Before a frame, outside Insert: something else (⌘Z, ⌘A, find, the
    /// agent) changed the caret or the text, so put the cursor back on a
    /// character, or take a selection as Visual.
    pub(super) fn vim_settle(&mut self) {
        if !self.vim_commands() || self.drag.is_some() {
            return;
        }
        let Some(sel) = self.core.sel else { return };
        if self.vim.is_visual() {
            let gone = self.vim.cursor(&self.core).is_none_or(|p| self.core.doc.blocks.iter().all(|b| b.id != p.block));
            if gone {
                self.vim.reset(&mut self.core);
            }
            return;
        }
        if !sel.is_collapsed() {
            self.vim.from_selection(&mut self.core);
            return;
        }
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == sel.caret.block) else { return };
        let t = &b.text.text;
        let o = t.floor_char_boundary(sel.caret.offset.min(t.len()));
        let at_end = o == t.len() || t.as_bytes()[o] == b'\n';
        let line_start = t[..o].rfind('\n').map_or(0, |i| i + 1);
        if at_end && o > line_start {
            let back = t[..o].char_indices().next_back().map_or(0, |(i, _)| i);
            self.core.sel = Some(Sel::caret(Pos { block: b.id, offset: back }));
        } else if o != sel.caret.offset {
            self.core.sel = Some(Sel::caret(Pos { block: b.id, offset: o }));
        }
    }
}

fn body_line() -> f32 {
    super::text::TextSpec::body(color::page_text()).line_height
}

/// Whether the cursor may be on `row`: a line of text wholly on screen, of
/// something taller (a picture) at least a line.
pub(super) fn in_view(row: Bounds<Pixels>, view: Bounds<Pixels>) -> bool {
    let seen = row.bottom().min(view.bottom()) - row.top().max(view.top());
    let need = if row.size.height > px(80.) { px(body_line()) } else { row.size.height };
    seen >= need - px(0.5)
}

/// A keystroke as Vim sees it: the character it types (shift included),
/// or its name; Ctrl with the letter.
fn to_vim_key(ks: &Keystroke) -> Option<VimKey> {
    let named = matches!(
        ks.key.as_str(),
        "escape" | "enter" | "backspace" | "left" | "right" | "up" | "down" | "tab" | "delete"
    );
    if ks.modifiers.control {
        let c = ks.key.chars().next()?;
        return (ks.key.chars().count() == 1).then(|| VimKey::ctrl(c));
    }
    if named {
        return Some(VimKey::named(&ks.key));
    }
    let typed = ks.key_char.as_deref().unwrap_or(ks.key.as_str());
    let mut chars = typed.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        // "space" and other names without a character
        return (ks.key == "space").then(|| VimKey::ch(' '));
    }
    Some(VimKey::ch(c))
}
