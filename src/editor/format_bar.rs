//! The format bar (format-bar.md): a small floating pill above a text
//! selection, as in Notion and Obsidian. It shows only for a selection
//! made and let go (not while dragging), never for a bare caret, in a code
//! block or in Vim Normal mode, and Escape hides it.
//!
//! Its buttons go through the same calls as the keys (`Editor::key` with
//! ⌘B's `Key::Bold`, the Turn actions), so undo, saving and block ids are
//! as with the keys. A press on it never takes the keys from the note,
//! except the link field's.

use super::{Editor, Key, TextField, TextFieldEvent};
use crate::design::tooltip::Tipped;
use crate::design::{alpha, color, icon};
use gpui::prelude::*;
use gpui::*;
use learning_skills_core::editor::vim::Mode;
use learning_skills_core::{BlockKind, Marks, Sel};

/// The bar's height, and how far it keeps from the selection.
pub(super) const BAR_H: f32 = 34.;
pub(super) const GAP: f32 = 8.;
const BUTTON: f32 = 26.;
const ICON: f32 = 15.;
/// "Turn into"'s arrow, and the room between the buttons.
const ARROW: f32 = 12.;
const APART: f32 = 2.;
/// Its width with the buttons, to centre it: their own sizes added up, so
/// it's right from the first frame. In order: the borders and the ends,
/// "Turn into", the marks and the link, two lines between them, and the
/// room between those nine.
const BAR_W: f32 = 2. + 8. + (12. + ICON + APART + ARROW) + (MARKS.len() + 1) as f32 * BUTTON + 2. * 5. + (MARKS.len() + 3) as f32 * APART;
/// The link field's width.
const LINK_W: f32 = 280.;
/// The most notes offered under the link field for `[[`.
const NOTE_HITS: usize = 5;

#[derive(Default)]
pub(super) struct State {
    /// No bar for this selection: Escape hid it, or a right-click made the
    /// selection. Another selection shows it.
    hidden_for: Option<Sel>,
    /// In Vim: the Visual selection is as the mouse let it go (the bar's).
    /// One made or changed with the keys has none; their marks are the
    /// keys' (owner on 932).
    pub(super) mouse_made: bool,
    /// "Turn into" is open.
    turn_open: bool,
    /// The link field, open.
    pub(super) link: Option<LinkField>,
    /// Where the bar was put for the selection it shows for.
    held: std::cell::Cell<Option<Held>>,
    /// The left button went down in the note and hasn't come up: no bar
    /// until it does, even when the drag ended early (a move without the
    /// button, a picture dragged).
    pub(super) pressed: bool,
    /// The list's scroll offset when the last frame was drawn: the bar is
    /// put by that frame's layout, moved by the scroll since.
    pub(super) painted_scroll: std::rc::Rc<std::cell::Cell<Option<Pixels>>>,
    /// The look the last frame was drawn in: the bar is put by its layout.
    look: std::cell::Cell<super::text::Look>,
    /// Where the last frame put it, in the window (the scroll trace's).
    pub(super) put_at: std::cell::Cell<Option<Point<Pixels>>>,
    /// For the tests: each frame drawn, whether the bar was in it, and
    /// whether the right-click menu was.
    #[cfg(test)]
    pub(super) frames: std::cell::RefCell<Vec<(bool, bool)>>,
    /// For the tests: each frame's place for the bar's top.
    #[cfg(test)]
    pub(super) placed: std::cell::RefCell<Vec<Pixels>>,
}

/// The bar's left edge, kept while the same selection is formatted: bold
/// letters are wider, and a bar centred on them again would slip away from
/// under the pointer. Another selection, or the note in another width or
/// look, gives it a new place.
#[derive(Clone, Copy, PartialEq)]
struct Held {
    sel: Option<Sel>,
    note_width: Pixels,
    look: super::text::Look,
    /// From the note's left edge, so it goes along with its pane.
    left: Pixels,
}

pub(super) struct LinkField {
    field: Entity<TextField>,
    _sub: Subscription,
    /// For `[[`: notes whose title has what's typed after it, (title, url).
    notes: Vec<(String, String)>,
}

/// Where the bar goes for a selection whose first line's top is `top` and
/// last line's bottom is `bottom`, its left edge at `left`: above, or below
/// when there's no room above `view_top`. The bar's top left.
pub(super) fn place(left: f32, top: f32, bottom: f32, view_top: f32) -> (Point<Pixels>, bool) {
    let x = left.max(4.);
    let above = top - GAP - BAR_H;
    if above >= view_top + 4. {
        (point(px(x), px(above)), false)
    } else {
        (point(px(x), px(bottom + GAP)), true)
    }
}

/// What the link field's text links to: `[[Title]]` (or `[[slug`) a note;
/// a bare address (`example.com`: a dot, no spaces, no scheme) on https;
/// anything else as typed. None: nothing (empty, or a note not found).
pub(super) fn link_target(text: &str) -> Option<String> {
    let t = text.trim();
    if let Some(inner) = t.strip_prefix("[[") {
        let name = inner.trim_end_matches("]]").trim();
        let note = super::wikilink::index().resolve(name).map(|n| n.slug.clone())?;
        return Some(learning_skills_core::links::NoteLink::parse_target(&note).url());
    }
    if t.is_empty() {
        return None;
    }
    // `https:`, `mailto:` and the like: a scheme, letters first.
    let has_scheme = t.split_once(':').is_some_and(|(s, _)| {
        s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    }) && !t.split_once(':').is_some_and(|(_, rest)| rest.chars().next().is_some_and(|c| c.is_ascii_digit()));
    let bare = !has_scheme && t.contains('.') && !t.contains(char::is_whitespace);
    Some(if bare { format!("https://{t}") } else { t.to_string() })
}

/// A mark the format bar and the right-click's Format ▸ both offer, in
/// this order: one list, so the two can't drift apart.
pub(super) struct MarkItem {
    /// Its icon, and the end of its ids (`format-bar-…`, `ctx-format-…`).
    pub name: &'static str,
    pub label: &'static str,
    /// The action its key runs: the key shown for it is read from the
    /// bindings (`shortcuts::key_of`).
    pub action: fn() -> Box<dyn Action>,
    /// The whole selection has it.
    pub has: fn(&Marks) -> bool,
    pub key: Key,
}

pub(super) const MARKS: [MarkItem; 5] = [
    MarkItem { name: "bold", label: "Bold", action: || Box::new(super::Bold), has: is_bold, key: Key::Bold },
    MarkItem { name: "italic", label: "Italic", action: || Box::new(super::Italic), has: is_italic, key: Key::Italic },
    MarkItem { name: "underline", label: "Underline", action: || Box::new(super::Underline), has: is_underline, key: Key::Underline },
    MarkItem { name: "strikethrough", label: "Strikethrough", action: || Box::new(super::Strike), has: is_strike, key: Key::Strike },
    MarkItem { name: "code", label: "Code", action: || Box::new(super::InlineCode), has: is_code, key: Key::InlineCode },
];

/// "Turn into": (icon, label, key), for the bar and Format ▸ alike.
pub(super) const TURNS: [(&str, &str, Key); 7] = [
    ("type", "Text", Key::TurnText),
    ("heading-1", "Heading 1", Key::TurnH1),
    ("heading-2", "Heading 2", Key::TurnH2),
    ("heading-3", "Heading 3", Key::TurnH3),
    ("list", "Bullet List", Key::TurnBullet),
    ("list-ordered", "Numbered List", Key::TurnNumbered),
    ("list-todo", "To-Do", Key::ToggleTodo),
];

fn is_bold(m: &Marks) -> bool {
    m.bold
}
fn is_italic(m: &Marks) -> bool {
    m.italic
}
fn is_underline(m: &Marks) -> bool {
    m.underline
}
fn is_strike(m: &Marks) -> bool {
    m.strike
}
fn is_code(m: &Marks) -> bool {
    m.code
}

impl Editor {
    /// Whether the bar shows now: a selection let go, in a note you can
    /// edit, with the keys (or the link field open), not in a code block,
    /// not in Vim Normal, not hidden by Escape, and with no right-click
    /// menu open (asked for itself: the menu takes the keys only after the
    /// first frame it's in). A grip's menu always has cells selected.
    pub(super) fn format_bar_wanted(&self, focused: bool) -> bool {
        if self.spell.menu.is_some() || self.format_bar.pressed {
            return false;
        }
        let Some(sel) = self.core.sel.filter(|s| !s.is_collapsed()) else { return false };
        if self.read_only || self.drag.is_some() || self.core.cells.is_some() {
            return false;
        }
        if !focused && self.format_bar.link.is_none() {
            return false;
        }
        if self.vim.on && self.vim.mode == Mode::Normal {
            return false;
        }
        if self.vim.on && self.vim.is_visual() && !self.format_bar.mouse_made {
            return false;
        }
        if self.format_bar.hidden_for == Some(sel) {
            return false;
        }
        let in_code = |id| self.core.doc.blocks.iter().find(|b| b.id == id).is_some_and(|b| matches!(b.kind, BlockKind::Code { .. }));
        !(in_code(sel.anchor.block) && in_code(sel.caret.block))
    }

    /// No bar for the selection as it is now.
    pub(super) fn format_bar_hide(&mut self) {
        self.format_bar.hidden_for = self.core.sel;
        self.format_bar.turn_open = false;
    }

    /// Another selection than the hidden one: it's forgotten, so the same
    /// words selected again later have their bar.
    pub(super) fn format_bar_settle(&mut self) {
        if self.format_bar.hidden_for != self.core.sel {
            self.format_bar.hidden_for = None;
        }
    }

    /// Escape while the bar shows: it hides, the selection stays. Whether
    /// it took the key.
    pub(super) fn format_bar_escape(&mut self, focused: bool) -> bool {
        if !self.format_bar_wanted(focused) {
            return false;
        }
        self.format_bar_hide();
        true
    }

    /// A button: what its key does.
    pub(super) fn format_with(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.format_bar.turn_open = false;
        self.key(key, window, cx);
        cx.notify();
    }

    pub(super) fn open_link_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.core.sel.and_then(|s| {
            let (a, _) = if s.anchor.block == s.caret.block && s.anchor.offset > s.caret.offset { (s.caret, s.anchor) } else { (s.anchor, s.caret) };
            self.core.doc.blocks.iter().find(|b| b.id == a.block).and_then(|b| b.text.marks_at_run(a.offset).link.clone())
        });
        let field = cx.new(|cx| {
            let mut f = TextField::new(cx).placeholder("Paste a link, or type [[ for a note");
            f.set_text(now.as_deref().unwrap_or(""), cx);
            f
        });
        field.update(cx, |f, cx| f.select_all(cx));
        let sub = cx.subscribe_in(&field, window, |ed, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit { .. } => {
                let text = field.read(cx).text().to_string();
                // `[[` with a note picked from the list: the first one.
                let target = link_target(&text).or_else(|| {
                    text.trim().starts_with("[[").then(|| ed.format_bar.link.as_ref().and_then(|l| l.notes.first().map(|n| n.1.clone()))).flatten()
                });
                // Once this key is handled: the note mustn't take the same
                // Return (a new paragraph) or Escape (the bar hidden).
                cx.defer_in(window, move |ed, window, cx| ed.apply_link(target, window, cx));
            }
            TextFieldEvent::Cancel => cx.defer_in(window, |ed, window, cx| ed.close_link_field(window, cx)),
            TextFieldEvent::Changed => {
                let text = field.read(cx).text().to_string();
                let notes = match text.trim().strip_prefix("[[") {
                    Some(q) => {
                        let index = super::wikilink::index();
                        index
                            .search(q.trim_end_matches("]]"), NOTE_HITS)
                            .into_iter()
                            .map(|i| {
                                let n = &index.notes[i];
                                (n.title.clone(), learning_skills_core::links::NoteLink::parse_target(&n.slug).url())
                            })
                            .collect()
                    }
                    None => Vec::new(),
                };
                if let Some(l) = ed.format_bar.link.as_mut() {
                    l.notes = notes;
                }
                cx.notify();
            }
        });
        let focus = field.focus_handle(cx);
        self.format_bar.turn_open = false;
        // The field is in the bar: hidden, it would have the keys unseen.
        self.format_bar.hidden_for = None;
        self.format_bar.link = Some(LinkField { field, _sub: sub, notes: Vec::new() });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The link field's Return: the selection links to `target` (None:
    /// nothing changes), and the keys go back to the note.
    fn apply_link(&mut self, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = target {
            self.core.set_link(Some(&url));
        }
        self.close_link_field(window, cx);
    }

    fn close_link_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.format_bar.link = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// `format_bar_anchor` for this frame: the last frame's lines moved by
    /// the scroll since it was drawn, so a note that's still moving has the
    /// bar beside its text, not a frame behind.
    pub(super) fn format_bar_anchor_now(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let (top, bottom, centre) = self.format_bar_anchor()?;
        let now = self.list.scroll_px_offset_for_scrollbar().y;
        let moved = self.format_bar.painted_scroll.get().map_or(px(0.), |then| now - then);
        Some((top + moved, bottom + moved, centre))
    }

    /// The selection's first line's top, last line's bottom and the
    /// centre to put the bar on, from the last frame's layout: read before
    /// the render clears it.
    pub(super) fn format_bar_anchor(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let sel = self.core.sel.filter(|s| !s.is_collapsed())?;
        let index_of = |id| self.core.doc.blocks.iter().position(|b| b.id == id);
        let (start, end) = if (index_of(sel.anchor.block), sel.anchor.offset) <= (index_of(sel.caret.block), sel.caret.offset) {
            (sel.anchor, sel.caret)
        } else {
            (sel.caret, sel.anchor)
        };
        let cache = self.text_cache.borrow();
        let first = cache.get(&start.block).map(|l| (l.caret_position(start.offset, false), l.line_height));
        let last = cache.get(&end.block).map(|l| (l.caret_position(end.offset, true), l.line_height));
        let (top, bottom, centre) = match (first, last) {
            (Some((a, _)), Some((b, h))) if a.y == b.y => (a.y, b.y + h, (a.x + b.x) / 2.),
            // Over several lines: centred on where it starts.
            (Some((a, _)), Some((b, h))) => (a.y, b.y + h, a.x),
            (Some((a, h)), None) => (a.y, a.y + h, a.x),
            (None, Some((b, h))) => (b.y, b.y + h, b.x),
            (None, None) => return None,
        };
        Some((top, bottom, centre))
    }

    /// The bar's left edge for a selection centred on `centre`, in a note
    /// drawn in `view`: where it was, for the same one.
    fn format_bar_left(&self, centre: Pixels, view: Bounds<Pixels>, look: super::text::Look) -> Pixels {
        let now = Held { sel: self.core.sel, note_width: view.size.width, look, left: centre - px(BAR_W / 2.) - view.left() };
        let held = self.format_bar.held.get().filter(|h| Held { left: now.left, ..*h } == now).unwrap_or(now);
        self.format_bar.held.set(Some(held));
        view.left() + held.left
    }

    /// The bar at `anchor` (`format_bar_anchor`), if it shows.
    pub(super) fn format_bar(&self, focused: bool, anchor: Option<(Pixels, Pixels, Pixels)>, view: Option<Bounds<Pixels>>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wanted = self.format_bar_wanted(focused);
        let look = self.format_bar.look.replace(super::text::look());
        #[cfg(test)]
        self.format_bar.frames.borrow_mut().push((wanted && anchor.is_some(), self.spell.menu.is_some()));
        let Some((top, bottom, centre)) = anchor.filter(|_| wanted) else {
            self.format_bar.held.set(None);
            self.format_bar.put_at.set(None);
            return None;
        };
        let view = view.unwrap_or_default();
        let left = self.format_bar_left(centre, view, look);
        let (at, _below) = place(f32::from(left), f32::from(top), f32::from(bottom), f32::from(view.top()));
        self.format_bar.put_at.set(Some(at));
        #[cfg(test)]
        self.format_bar.placed.borrow_mut().push(at.y);
        Some(deferred(anchored().position(at).child(self.format_bar_body((top, bottom, view, look), cx))).with_priority(3).into_any_element())
    }

    /// `put`: the lines, the note's place and the look it was put by.
    fn format_bar_body(&self, put: (Pixels, Pixels, Bounds<Pixels>, super::text::Look), cx: &mut Context<Self>) -> AnyElement {
        let fb = &self.format_bar;
        let me = cx.entity().downgrade();
        let surface = div()
            .id("format-bar")
            .debug_selector(|| "format-bar".into())
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .rounded(px(crate::design::shape::card_r()))
            .bg(color::popover())
            .shadow(crate::design::shadow::popover())
            .border_1()
            .border_color(color::border())
            .text_size(px(crate::design::shape::ui_text()))
            .text_color(color::foreground())
            // A press here never moves the caret or takes the keys.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        // It was put by the last frame's layout. If this one's is another,
        // it follows now, not when something else draws.
        let follow = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let moved = |ed: &Editor| ed.format_bar_anchor().is_some_and(|(top, bottom, _)| (top, bottom, ed.list.viewport_bounds(), super::text::look()) != put);
                if me.upgrade().is_some_and(|ed| moved(ed.read(cx))) {
                    window.defer(cx, |window, _| window.refresh());
                }
            },
        )
        .absolute()
        .size_0();
        if let Some(l) = &fb.link {
            let notes = l.notes.clone();
            return surface
                .w(px(LINK_W))
                .p(px(4.))
                .child(div().h(px(BAR_H - 10.)).px(px(6.)).flex().items_center().child(l.field.clone()))
                .children(notes.into_iter().enumerate().map(|(i, (title, url))| {
                    div()
                        .id(("format-bar-note", i))
                        .debug_selector(move || format!("format-bar-note-{i}"))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(crate::design::shape::radius()))
                        .cursor_pointer()
                        .hover(|s| s.bg(color::accent()))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title)
                        .on_click(cx.listener(move |ed, _, window, cx| ed.apply_link(Some(url.clone()), window, cx)))
                }))
                .into_any_element();
        }
        let mark = |m: &MarkItem, on: bool| {
            let key = m.key;
            // The bar's old id for Strikethrough is kept.
            let id: &'static str = match m.name {
                "bold" => "format-bar-bold",
                "italic" => "format-bar-italic",
                "underline" => "format-bar-underline",
                "strikethrough" => "format-bar-strike",
                _ => "format-bar-code",
            };
            button(id, m.name, on)
                .tip(m.label, crate::shortcuts::key_of((m.action)().as_ref(), cx))
                .on_click(cx.listener(move |ed, _, window, cx| ed.format_with(key, window, cx)))
        };
        let c = &self.core;
        let row = div()
            .h(px(BAR_H))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(APART))
            .child(
                div()
                    .id("format-bar-turn")
                    .debug_selector(|| "format-bar-turn".into())
                    .h(px(BUTTON))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(APART))
                    .rounded(px(crate::design::shape::radius()))
                    .cursor_pointer()
                    .hover(|s| s.bg(color::accent()))
                    .when(fb.turn_open, |d| d.bg(color::accent()))
                    .child(icon("type", ICON, color::foreground()))
                    .child(icon("chevron-down", ARROW, color::muted_foreground()))
                    .tip("Turn into", None)
                    .on_click(cx.listener(|ed, _, _, cx| {
                        ed.format_bar.turn_open = !ed.format_bar.turn_open;
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(color::border()))
            .children(MARKS.iter().map(|m| mark(m, c.has_mark(m.has))))
            .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(color::border()))
            .child(
                button("format-bar-link", "link", c.has_mark(|m| m.link.is_some()))
                    .tip("Link", None)
                    .on_click(cx.listener(|ed, _, window, cx| ed.open_link_field(window, cx))),
            );
        let turn_menu = fb.turn_open.then(|| {
            let item = |i: usize, (name, label, key): (&'static str, &'static str, Key)| {
                div()
                    .id(("format-bar-turn-item", i))
                    .debug_selector(move || format!("format-bar-turn-{i}"))
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(crate::design::shape::radius()))
                    .cursor_pointer()
                    .hover(|s| s.bg(color::accent()))
                    .child(icon(name, ICON, color::muted_foreground()))
                    .child(label)
                    .on_click(cx.listener(move |ed, _, window, cx| ed.format_with(key, window, cx)))
            };
            div()
                .p(px(4.))
                .border_t_1()
                .border_color(color::border())
                .children(TURNS.into_iter().enumerate().map(|(i, t)| item(i, t)))
        });
        surface.child(follow).child(row).children(turn_menu).into_any_element()
    }
}

/// A square button with a Lucide icon; `on`: the whole selection has it,
/// an accent tint behind the icon (level b).
fn button(id: &'static str, name: &'static str, on: bool) -> Stateful<Div> {
    let tint = if on { color::primary() } else { color::foreground() };
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::design::shape::radius()))
        .cursor_pointer()
        .when(on, |d| d.bg(alpha(color::primary(), 0.16)))
        .when(!on, |d| d.hover(|s| s.bg(color::accent())))
        .child(icon(name, ICON, tint))
}

#[cfg(test)]
#[path = "format_bar_tests.rs"]
mod tests;
