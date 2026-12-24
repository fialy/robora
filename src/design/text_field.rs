//! A text field: one line (a rename, the find box) or a few that wrap and
//! grow (the agent's composer). Built from the editor's pieces: its text
//! element draws the text, caret, selection and composition; the input
//! method talks to it as to the editor (UTF-16 offsets, converted and
//! clamped); the core's grapheme and word stepping move the caret.
//!
//! ```ignore
//! let field = cx.new(|cx| TextField::new(cx).placeholder("Message Claude…").multi_line(6));
//! cx.subscribe(&field, |ws, field, ev: &TextFieldEvent, cx| { … });
//! ```
//!
//! The text and selection live in a [`Buffer`], which does every edit and
//! motion without a window, so they're tested on their own.

use crate::design::color;
use crate::editor::input::{clamp_range, from16, live_marked, to16};
use crate::editor::text::{LayoutCache, RichTextElement, TextSpec, new_cache};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::editor::{next_word, prev_word, step_back, step_forward, word_at};
use learning_skills_core::{BlockId, RichText};
use std::ops::Range;
use std::time::{Duration, Instant};

actions!(
    text_field,
    [
        Left, Right, SelectLeft, SelectRight,
        WordLeft, WordRight, SelectWordLeft, SelectWordRight,
        LineStart, LineEnd, SelectLineStart, SelectLineEnd,
        Up, Down, SelectUp, SelectDown,
        Backspace, Delete, DeleteWordBack, DeleteToLineStart,
        SelectAll, Copy, Cut, Paste, Undo, Redo,
        Cancel, Submit, ShiftSubmit,
    ]
);

/// The key context the field's bindings live in. Deeper than "Editor" or
/// "Workspace" wherever the field sits, so its keys win while it's focused.
const CONTEXT: &str = "TextField";

/// The one block id in a field's own layout cache.
const ID: BlockId = BlockId(0);

/// How wide a one-line field lays its text out: wide enough never to wrap.
/// The field shows a window on it, scrolled to keep the caret in view.
const UNWRAPPED_W: f32 = 20_000.;


pub fn init(cx: &mut App) {
    super::blink::init(cx);
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", Left, c),
        KeyBinding::new("ctrl-b", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("ctrl-f", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", LineStart, c),
        KeyBinding::new("home", LineStart, c),
        KeyBinding::new("ctrl-a", LineStart, c),
        KeyBinding::new("cmd-right", LineEnd, c),
        KeyBinding::new("end", LineEnd, c),
        KeyBinding::new("ctrl-e", LineEnd, c),
        KeyBinding::new("cmd-shift-left", SelectLineStart, c),
        KeyBinding::new("shift-home", SelectLineStart, c),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, c),
        KeyBinding::new("shift-end", SelectLineEnd, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("ctrl-h", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("ctrl-d", Delete, c),
        KeyBinding::new("alt-backspace", DeleteWordBack, c),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", ShiftSubmit, c),
    ]);
}

// ---- the buffer: text, selection, every edit and motion ----

/// A field's text and selection. Offsets are UTF-8 bytes on char
/// boundaries; every method keeps them so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    pub text: String,
    /// The fixed end of the selection.
    pub anchor: usize,
    /// The moving end: where the caret is drawn.
    pub caret: usize,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self { text: text.to_string(), anchor: text.len(), caret: text.len() }
    }

    /// The selection in order.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.caret
    }

    pub fn selected(&self) -> &str {
        &self.text[self.range()]
    }

    /// `o` inside the text, on a char boundary.
    fn fit(&self, o: usize) -> usize {
        self.text.floor_char_boundary(o.min(self.text.len()))
    }

    /// Put the caret at `o`; with `extend`, keep the anchor.
    pub fn move_to(&mut self, o: usize, extend: bool) {
        self.caret = self.fit(o);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select(&mut self, r: Range<usize>) {
        let r = clamp_range(&self.text, r);
        self.anchor = r.start;
        self.caret = r.end;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// ←: a selection collapses to its start; else back a character.
    pub fn left(&mut self, extend: bool) {
        if !extend && !self.is_collapsed() {
            let s = self.range().start;
            return self.move_to(s, false);
        }
        self.move_to(step_back(&self.text, self.caret), extend);
    }

    pub fn right(&mut self, extend: bool) {
        if !extend && !self.is_collapsed() {
            let e = self.range().end;
            return self.move_to(e, false);
        }
        self.move_to(step_forward(&self.text, self.caret), extend);
    }

    /// ⌥←: the start of the word before (a selection's start).
    pub fn word_left(&mut self, extend: bool) {
        let from = if extend { self.caret } else { self.range().start };
        self.move_to(prev_word(&self.text, from), extend);
    }

    pub fn word_right(&mut self, extend: bool) {
        let from = if extend { self.caret } else { self.range().end };
        self.move_to(next_word(&self.text, from), extend);
    }

    /// Replace `r` (clamped) with `s`; the caret goes after it.
    pub fn replace(&mut self, r: Range<usize>, s: &str) {
        let r = clamp_range(&self.text, r);
        self.text.replace_range(r.clone(), s);
        self.move_to(r.start + s.len(), false);
    }

    /// Typing: `s` in place of the selection.
    pub fn insert(&mut self, s: &str) {
        self.replace(self.range(), s);
    }

    /// ⌫: the selection, or the character before the caret. `false` when
    /// there was nothing to delete.
    pub fn backspace(&mut self) -> bool {
        if !self.is_collapsed() {
            self.insert("");
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        self.replace(step_back(&self.text, self.caret)..self.caret, "");
        true
    }

    /// ⌦: the selection, or the character after the caret.
    pub fn delete(&mut self) -> bool {
        if !self.is_collapsed() {
            self.insert("");
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        self.replace(self.caret..step_forward(&self.text, self.caret), "");
        true
    }

    /// ⌥⌫: the selection, or back to the previous word's start.
    pub fn delete_word_back(&mut self) -> bool {
        let to = prev_word(&self.text, self.caret);
        self.delete_back_to(to)
    }

    /// ⌘⌫ (with the line's start): the selection, or back to `o`.
    pub fn delete_back_to(&mut self, o: usize) -> bool {
        if !self.is_collapsed() {
            self.insert("");
            return true;
        }
        let o = self.fit(o);
        if o >= self.caret {
            return false;
        }
        self.replace(o..self.caret, "");
        true
    }
}

/// Pasted or typed text for a one-line field: newlines (and carriage
/// returns) removed.
pub fn single_line(s: &str) -> String {
    s.chars().filter(|c| *c != '\n' && *c != '\r').collect()
}

// ---- history ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// Undo / redo of the field's own edits. Typing (or deleting) in a row,
/// each within `COALESCE` of the last, is one step.
#[derive(Default)]
struct History {
    undo: Vec<Buffer>,
    redo: Vec<Buffer>,
    last: Option<(EditKind, Instant)>,
}

const COALESCE: Duration = Duration::from_millis(1000);

impl History {
    /// Before an edit of `kind`: keep `before` as an undo step unless the
    /// edit joins the one before it.
    fn record(&mut self, kind: EditKind, before: &Buffer, now: Instant) {
        let joins = kind != EditKind::Other
            && self.last.is_some_and(|(k, at)| k == kind && now.duration_since(at) < COALESCE);
        if !joins {
            self.undo.push(before.clone());
        }
        self.redo.clear();
        self.last = Some((kind, now));
    }

    /// A move between edits: the next edit starts a step of its own.
    fn break_run(&mut self) {
        self.last = None;
    }

    fn undo(&mut self, now: &Buffer) -> Option<Buffer> {
        let prev = self.undo.pop()?;
        self.redo.push(now.clone());
        self.last = None;
        Some(prev)
    }

    fn redo(&mut self, now: &Buffer) -> Option<Buffer> {
        let next = self.redo.pop()?;
        self.undo.push(now.clone());
        self.last = None;
        Some(next)
    }
}

// ---- the field ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// Enter; ⇧Enter in a one-line field (`shift`: the find box goes back).
    Submit { shift: bool },
    /// Escape.
    Cancel,
    /// The text changed by typing, deleting, pasting, undo. Not by
    /// `set_text`.
    Changed,
}

/// `jk` was typed in a field that asked for it (`set_jk`): the text is as
/// it was before the `j`. An event of its own, as no other field has it.
pub struct JkTyped;

/// ⌘V of files or a picture alone, in a field that takes them
/// (`set_takes_files`): the clipboard, for its owner to hand over. An
/// event of its own, as no other field has it.
pub struct FilesPasted(pub ClipboardItem);

/// What a held press selects by: a double press's word stays selected.
#[derive(Clone, Debug)]
enum Drag {
    Char,
    Word(Range<usize>),
    All,
}

pub struct TextField {
    focus: FocusHandle,
    buf: Buffer,
    /// The input method's composition, drawn underlined.
    marked: Option<Range<usize>>,
    placeholder: SharedString,
    /// `Some(n)`: wraps, Enter's ⇧ variant breaks lines, and the field
    /// grows to `n` lines, then scrolls.
    max_lines: Option<usize>,
    size: f32,
    line_height: f32,
    /// The text in the colour of what it sits in (a sidebar row's title),
    /// not the usual foreground.
    inherit_color: bool,
    /// The colour the text was last drawn in.
    #[cfg(test)]
    pub drawn_color: std::cell::Cell<Option<Hsla>>,
    weight: FontWeight,
    cache: LayoutCache,
    history: History,
    /// `jk` is an event here, not text.
    jk: bool,
    /// ⌘V of files is `FilesPasted` rather than their names as text.
    takes_files: bool,
    /// A key typed in (OpenRouter's): drawn as `*`, never copied, plain
    /// characters only (so each is one byte, and the stars line up).
    #[cfg(feature = "openrouter")]
    secret: bool,
    /// A `j` was typed just now: the field before it and after it, and
    /// when (a `k` counts within core's `JK_TIMEOUT`).
    j: Option<(Buffer, Buffer, Instant)>,
    /// That `j`'s change isn't told yet (`TextFieldEvent::Changed`): it's
    /// told with the next change, or when the `jk` time runs out
    /// (`j_timer`), so a search doesn't flash for `jk`.
    j_untold: bool,
    j_timer: Option<Task<()>>,
    /// ↑/↓'s column, kept across a run of them.
    target_x: Option<Pixels>,
    drag: Option<Drag>,
    /// One line: how far the text is scrolled left.
    scroll_x: Pixels,
    /// Several lines: the scroll area.
    scroll: ScrollHandle,
    /// The caret moved or the text changed: bring the caret into view after
    /// the next layout.
    reveal: bool,
    /// A right-click opens Cut, Copy, Paste and Select All (`edit_menu`).
    edit_menu: bool,
    /// That menu, open at this point in the window.
    menu_at: Option<Point<Pixels>>,
}

impl EventEmitter<TextFieldEvent> for TextField {}
impl EventEmitter<JkTyped> for TextField {}
impl EventEmitter<FilesPasted> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buf: Buffer::default(),
            marked: None,
            placeholder: SharedString::default(),
            max_lines: None,
            size: 13.,
            line_height: 20.,
            inherit_color: false,
            #[cfg(test)]
            drawn_color: std::cell::Cell::new(None),
            weight: FontWeight::NORMAL,
            cache: new_cache(),
            history: History::default(),
            jk: false,
            takes_files: false,
            #[cfg(feature = "openrouter")]
            secret: false,
            j: None,
            j_untold: false,
            j_timer: None,
            target_x: None,
            drag: None,
            scroll_x: px(0.),
            scroll: ScrollHandle::new(),
            reveal: false,
            edit_menu: false,
            menu_at: None,
        }
    }

    /// A right-click or Control-click opens Cut, Copy, Paste and Select
    /// All, each doing what its key does (right-click-menus.md).
    pub fn edit_menu(mut self) -> Self {
        self.edit_menu = true;
        self
    }

    /// A field for a key: stars, no copying.
    #[cfg(feature = "openrouter")]
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    /// Empty, with no undo back to what was in it.
    #[cfg(feature = "openrouter")]
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.buf = Buffer::default();
        self.history = History::default();
        self.j = None;
        // A `j` held back goes too: its timer never tells of it.
        self.j_untold = false;
        self.j_timer = None;
        self.marked = None;
        cx.notify();
    }

    pub fn placeholder(mut self, s: impl Into<SharedString>) -> Self {
        self.placeholder = s.into();
        self
    }

    /// Change the placeholder of a field already made.
    pub fn set_placeholder(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = s.into();
        cx.notify();
    }

    /// Wrap, take ⇧Enter as a line break, grow to `max_lines`, then scroll.
    pub fn multi_line(mut self, max_lines: usize) -> Self {
        self.max_lines = Some(max_lines.max(1));
        self
    }

    /// Text size and line height in points, and weight.
    pub fn set_style(&mut self, size: f32, line_height: f32, weight: FontWeight, cx: &mut Context<Self>) {
        (self.size, self.line_height, self.weight) = (size, line_height, weight);
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.buf.text
    }

    /// What's drawn: the text, or a star for each of a secret's characters.
    fn shown_text(&self) -> String {
        #[cfg(feature = "openrouter")]
        if self.secret {
            return "*".repeat(self.buf.text.len());
        }
        self.buf.text.clone()
    }

    /// Replace the text (newlines dropped in a one-line field), caret at
    /// the end. An undo step; no `Changed`.
    pub fn set_text(&mut self, s: &str, cx: &mut Context<Self>) {
        let s = self.accept(s);
        if s == self.buf.text {
            return;
        }
        self.history.record(EditKind::Other, &self.buf, Instant::now());
        self.buf = Buffer::new(&s);
        self.marked = None;
        self.reveal = true;
        cx.notify();
    }

    pub fn set_inherit_color(&mut self, on: bool, cx: &mut Context<Self>) {
        self.inherit_color = on;
        cx.notify();
    }

    /// The selected text.
    #[cfg(test)]
    pub fn selected_text(&self) -> &str {
        self.buf.selected()
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buf.select_all();
        cx.notify();
    }

    /// The caret at the end, nothing selected.
    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.buf.text.len();
        self.motion(false, |f| f.buf.move_to(end, false), cx);
    }

    /// Whether ⌘V of files (or a picture alone) is an event
    /// (`FilesPasted`) rather than text.
    pub fn set_takes_files(&mut self, on: bool) {
        self.takes_files = on;
    }

    /// Whether `jk` is an event (`JkTyped`) rather than text.
    pub fn set_jk(&mut self, on: bool) {
        self.jk = on;
    }

    /// Something came after a `j`: a `k` now is a letter.
    pub fn forget_j(&mut self, cx: &mut Context<Self>) {
        self.j = None;
        // A `j` held back is told now: it's text.
        if self.j_untold {
            self.changed(cx);
        }
    }

    /// The text changed: told, with a `j` held back before it.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.j_untold = false;
        self.j_timer = None;
        cx.emit(TextFieldEvent::Changed);
    }

    /// A fresh `j` that may start `jk`: told with the next change, or once
    /// the `jk` time has run out.
    fn hold_j(&mut self, cx: &mut Context<Self>) {
        let was = self.j_untold;
        self.j_untold = true;
        // One already held (`jj`): the first is told now.
        if was {
            cx.emit(TextFieldEvent::Changed);
        }
        self.j_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(learning_skills_core::editor::vim::JK_TIMEOUT).await;
            let _ = this.update(cx, |f, cx| {
                if f.j_untold {
                    f.j = None;
                    f.changed(cx);
                    cx.notify();
                }
            });
        }));
    }

    /// The text as a search should take it: without a fresh `j` that may
    /// still start `jk` (`hold_j`).
    pub fn query(&self) -> &str {
        match &self.j {
            Some((before, after, _)) if self.j_untold && *after == self.buf => &before.text,
            _ => &self.buf.text,
        }
    }

    fn multi(&self) -> bool {
        self.max_lines.is_some()
    }

    /// Incoming text as this field takes it.
    fn accept(&self, s: &str) -> String {
        #[cfg(feature = "openrouter")]
        if self.secret {
            return s.chars().filter(|c| c.is_ascii_graphic()).collect();
        }
        if self.multi() { s.replace("\r\n", "\n") } else { single_line(s) }
    }

    /// Typing or moving: the caret comes into view.
    fn active(&mut self) {
        self.reveal = true;
        self.j = None;
    }

    /// An edit through the buffer. `f` says whether anything changed.
    fn edit(&mut self, kind: EditKind, f: impl FnOnce(&mut Buffer) -> bool, cx: &mut Context<Self>) {
        let before = self.buf.clone();
        if !f(&mut self.buf) || self.buf == before {
            return;
        }
        if self.buf.text != before.text {
            self.history.record(kind, &before, Instant::now());
            self.changed(cx);
        }
        self.marked = None;
        self.target_x = None;
        self.active();
        if self.j_untold {
            self.changed(cx);
        }
        cx.notify();
    }

    /// A move: no edit, ends a typing run.
    fn motion(&mut self, keep_column: bool, f: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        f(self);
        self.marked = None;
        self.history.break_run();
        if !keep_column {
            self.target_x = None;
        }
        self.active();
        // A `j` held back is text now: told.
        if self.j_untold {
            self.changed(cx);
        }
        cx.notify();
    }

    /// The caret's visual row in the last layout: (start, end). A field
    /// not laid out yet: the whole text.
    fn row_bounds(&self) -> (usize, usize) {
        let cache = self.cache.borrow();
        let row = cache.get(&ID).and_then(|l| l.row_for(self.buf.caret).map(|r| l.rows[r].range.clone()));
        let r = row.unwrap_or(0..self.buf.text.len());
        (self.buf.fit(r.start), self.buf.fit(r.end))
    }

    /// ↑/↓: the row above or below at the same column; past the first or
    /// last row, the text's start or end (one line: those at once).
    fn vertical(&mut self, dir: i32, extend: bool) {
        let target = {
            let cache = self.cache.borrow();
            cache.get(&ID).and_then(|l| {
                let r = l.row_for(self.buf.caret)?;
                let dest = r as i32 + dir;
                if dest < 0 || dest as usize >= l.rows.len() {
                    return None;
                }
                let x = self.target_x.unwrap_or(l.position_for(self.buf.caret).x);
                let row = &l.rows[dest as usize];
                let y = l.bounds.top() + row.y + row.h / 2.;
                Some((l.index_for(point(x, y)), x))
            })
        };
        match target {
            Some((o, x)) => {
                self.target_x = Some(x);
                self.buf.move_to(o, extend);
            }
            None => {
                let o = if dir < 0 { 0 } else { self.buf.text.len() };
                self.buf.move_to(o, extend);
            }
        }
    }

    /// The byte offset under a window point.
    fn offset_at(&self, p: Point<Pixels>) -> usize {
        let cache = self.cache.borrow();
        let o = cache.get(&ID).map_or(self.buf.text.len(), |l| l.index_for(p));
        self.buf.fit(o)
    }

    fn on_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_menu && crate::context_menu::asks(ev) {
            return self.open_menu(ev, window, cx);
        }
        cx.stop_propagation();
        super::blink::touch(cx);
        window.focus(&self.focus, cx);
        let o = self.offset_at(ev.position);
        self.motion(
            false,
            |f| match ev.click_count {
                0 | 1 => {
                    f.buf.move_to(o, ev.modifiers.shift);
                    f.drag = Some(Drag::Char);
                }
                2 => {
                    let (a, b) = word_at(&f.buf.text, o);
                    f.buf.select(a..b);
                    f.drag = Some(Drag::Word(a..b));
                }
                _ => {
                    f.buf.select_all();
                    f.drag = Some(Drag::All);
                }
            },
            cx,
        );
    }

    fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else { return };
        let o = self.offset_at(p);
        let before = (self.buf.anchor, self.buf.caret);
        match drag {
            Drag::Char => self.buf.move_to(o, true),
            Drag::Word(w) => {
                let (a, b) = word_at(&self.buf.text, o);
                if a < w.start {
                    (self.buf.anchor, self.buf.caret) = (w.end, a);
                } else if b > w.end {
                    (self.buf.anchor, self.buf.caret) = (w.start, b);
                } else {
                    self.buf.select(w);
                }
            }
            Drag::All => {}
        }
        if (self.buf.anchor, self.buf.caret) != before {
            self.reveal = true;
            cx.notify();
        }
    }

    /// After the layout: keep the caret in view, scrolling a one-line
    /// field sideways or a full multi-line one up and down.
    fn after_layout(&mut self, view: Bounds<Pixels>, cx: &mut Context<Self>) {
        let cache = self.cache.borrow();
        let Some(l) = cache.get(&ID) else { return };
        if self.multi() {
            if !std::mem::take(&mut self.reveal) {
                return;
            }
            let vb = self.scroll.bounds();
            let top = l.position_for(self.buf.caret).y;
            let bottom = top + l.line_height;
            let off = self.scroll.offset();
            let mut y = off.y;
            if top < vb.top() {
                y += vb.top() - top;
            } else if bottom > vb.bottom() {
                y -= bottom - vb.bottom();
            }
            let y = y.clamp(-self.scroll.max_offset().y, px(0.));
            if y != off.y {
                self.scroll.set_offset(point(off.x, y));
                cx.notify();
            }
            return;
        }
        // One line: the text's left edge is `view.left() - scroll_x`.
        let caret_x = l.position_for(self.buf.caret).x - l.bounds.left();
        let end_x = l.position_for(self.buf.text.len()).x - l.bounds.left();
        let room = (view.size.width - px(2.)).max(px(0.));
        let mut sx = self.scroll_x;
        if std::mem::take(&mut self.reveal) {
            if caret_x < sx {
                sx = caret_x;
            } else if caret_x > sx + room {
                sx = caret_x - room;
            }
        }
        // Never scrolled past the text's end (after a delete, say).
        sx = sx.min((end_x - room).max(px(0.))).max(px(0.));
        if sx != self.scroll_x {
            self.scroll_x = sx;
            cx.notify();
        }
    }

    // ---- actions ----

    fn copy(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "openrouter")]
        if self.secret {
            return;
        }
        if !self.buf.is_collapsed() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.buf.selected().to_string()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        self.edit(EditKind::Other, |b| !b.is_collapsed() && b.backspace(), cx)
    }

    /// The edit menu, at the pointer; a selection stays as it is.
    fn open_menu(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.menu_at = Some(ev.position);
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu_at = None;
        cx.notify();
    }

    fn menu(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
        let has_sel = !self.buf.is_collapsed();
        // Each row's key is the field's own, read from its bindings.
        let item = |id: &'static str, label: &'static str, action: &dyn Action, run: fn(&mut TextField, &mut Context<TextField>)| {
            MenuItem::new(id, label).key(crate::shortcuts::key_of(action, cx)).on_click(cx.listener(move |f, _, window, cx| {
                f.close_menu(cx);
                window.focus(&f.focus, cx);
                run(f, cx);
            }))
        };
        let pop = Popover::new("field-menu")
            .on_dismiss(cx.listener(|f, _: &(), _, cx| f.close_menu(cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(item("field-menu-cut", "Cut", &Cut, TextField::cut).disabled(!has_sel))
            .child(item("field-menu-copy", "Copy", &Copy, TextField::copy).disabled(!has_sel))
            .child(item("field-menu-paste", "Paste", &Paste, TextField::paste))
            .child(MenuSeparator::new())
            .child(item("field-menu-select-all", "Select All", &SelectAll, |f, cx| f.motion(false, |f| f.buf.select_all(), cx)));
        deferred(anchored().position(at).snap_to_window_with_margin(px(EDGE)).child(pop)).with_priority(1).into_any_element()
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if self.takes_files
            && let Some(item) = cx.read_from_clipboard()
            && (crate::file_chips::pasted_paths(&item).is_some() || crate::file_chips::pasted_picture(&item).is_some())
        {
            cx.emit(FilesPasted(item));
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        let text = self.accept(&text);
        self.edit(EditKind::Other, |b| { b.insert(&text); true }, cx);
    }

    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        let got = if redo { self.history.redo(&self.buf) } else { self.history.undo(&self.buf) };
        if let Some(b) = got {
            self.buf = b;
            self.marked = None;
            self.active();
            self.changed(cx);
            cx.notify();
        }
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let lh = self.line_height;
        let text_color = if self.inherit_color { window.text_style().color } else { color::foreground() };
        #[cfg(test)]
        self.drawn_color.set(Some(text_color));
        let el = RichTextElement {
            nowrap: false,
            fit: false,
        selection_color: None,
            id: ID,
            text: RichText::plain(self.shown_text()),
            spec: TextSpec {
                size: self.size,
                line_height: lh,
                weight: self.weight,
                color: text_color,
                mono: false,
                // A control's text: the system font, whatever the note's.
                font: crate::editor::text::BodyFont::System,
                heading: None,
                highlights: None,
                web: false,
            },
            cache: self.cache.clone(),
            caret: Some(self.buf.caret),
            selection: (focused && !self.buf.is_collapsed()).then(|| self.buf.range()),
            show_caret: focused && self.buf.is_collapsed(),
            caret_at_row_end: false,
            placeholder: (!self.placeholder.is_empty()).then(|| self.placeholder.clone()),
            placeholder_color: color::placeholder(),
            marked: self.marked.clone(),
            misspelled: vec![],
            block_caret: false,
            search_hits: vec![],
        };
        let content = match self.max_lines {
            Some(n) => div()
                .id("text-field-scroll")
                .w_full()
                .max_h(px(lh * n as f32))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(el)
                .into_any_element(),
            None => div()
                .w_full()
                .h(px(lh))
                .overflow_hidden()
                .relative()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(-self.scroll_x)
                        .w(px(UNWRAPPED_W))
                        .child(el),
                )
                .into_any_element(),
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        let dragging = self.drag.is_some();
        div()
            .id(("text-field", cx.entity_id()))
            .debug_selector({
                let id = cx.entity_id();
                move || format!("text-field-{id}")
            })
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_w_0()
            .cursor(CursorStyle::IBeam)
            .text_size(px(self.size))
            .on_action(cx.listener(|f, _: &Left, _, cx| f.motion(false, |f| f.buf.left(false), cx)))
            .on_action(cx.listener(|f, _: &Right, _, cx| f.motion(false, |f| f.buf.right(false), cx)))
            .on_action(cx.listener(|f, _: &SelectLeft, _, cx| f.motion(false, |f| f.buf.left(true), cx)))
            .on_action(cx.listener(|f, _: &SelectRight, _, cx| f.motion(false, |f| f.buf.right(true), cx)))
            .on_action(cx.listener(|f, _: &WordLeft, _, cx| f.motion(false, |f| f.buf.word_left(false), cx)))
            .on_action(cx.listener(|f, _: &WordRight, _, cx| f.motion(false, |f| f.buf.word_right(false), cx)))
            .on_action(cx.listener(|f, _: &SelectWordLeft, _, cx| f.motion(false, |f| f.buf.word_left(true), cx)))
            .on_action(cx.listener(|f, _: &SelectWordRight, _, cx| f.motion(false, |f| f.buf.word_right(true), cx)))
            .on_action(cx.listener(|f, _: &LineStart, _, cx| {
                let (s, _) = f.row_bounds();
                f.motion(false, |f| f.buf.move_to(s, false), cx)
            }))
            .on_action(cx.listener(|f, _: &LineEnd, _, cx| {
                let (_, e) = f.row_bounds();
                f.motion(false, |f| f.buf.move_to(e, false), cx)
            }))
            .on_action(cx.listener(|f, _: &SelectLineStart, _, cx| {
                let (s, _) = f.row_bounds();
                f.motion(false, |f| f.buf.move_to(s, true), cx)
            }))
            .on_action(cx.listener(|f, _: &SelectLineEnd, _, cx| {
                let (_, e) = f.row_bounds();
                f.motion(false, |f| f.buf.move_to(e, true), cx)
            }))
            .on_action(cx.listener(|f, _: &Up, _, cx| f.motion(true, |f| f.vertical(-1, false), cx)))
            .on_action(cx.listener(|f, _: &Down, _, cx| f.motion(true, |f| f.vertical(1, false), cx)))
            .on_action(cx.listener(|f, _: &SelectUp, _, cx| f.motion(true, |f| f.vertical(-1, true), cx)))
            .on_action(cx.listener(|f, _: &SelectDown, _, cx| f.motion(true, |f| f.vertical(1, true), cx)))
            .on_action(cx.listener(|f, _: &Backspace, _, cx| f.edit(EditKind::Deleting, Buffer::backspace, cx)))
            .on_action(cx.listener(|f, _: &Delete, _, cx| f.edit(EditKind::Deleting, Buffer::delete, cx)))
            .on_action(cx.listener(|f, _: &DeleteWordBack, _, cx| f.edit(EditKind::Other, Buffer::delete_word_back, cx)))
            .on_action(cx.listener(|f, _: &DeleteToLineStart, _, cx| {
                let (s, _) = f.row_bounds();
                f.edit(EditKind::Other, |b| b.delete_back_to(s), cx)
            }))
            .on_action(cx.listener(|f, _: &SelectAll, _, cx| f.motion(false, |f| f.buf.select_all(), cx)))
            .on_action(cx.listener(|f, _: &Copy, _, cx| f.copy(cx)))
            .on_action(cx.listener(|f, _: &Cut, _, cx| f.cut(cx)))
            .on_action(cx.listener(|f, _: &Paste, _, cx| f.paste(cx)))
            .on_action(cx.listener(|f, _: &Undo, _, cx| f.undo(false, cx)))
            .on_action(cx.listener(|f, _: &Redo, _, cx| f.undo(true, cx)))
            // The Edit menu sends the editor's actions to whatever has the
            // focus: here they do what the field's own keys do.
            .on_action(cx.listener(|f, _: &crate::editor::SelectAll, _, cx| f.motion(false, |f| f.buf.select_all(), cx)))
            .on_action(cx.listener(|f, _: &crate::editor::Copy, _, cx| f.copy(cx)))
            .on_action(cx.listener(|f, _: &crate::editor::Cut, _, cx| f.cut(cx)))
            .on_action(cx.listener(|f, _: &crate::editor::Paste, _, cx| f.paste(cx)))
            .on_action(cx.listener(|f, _: &crate::editor::Undo, _, cx| f.undo(false, cx)))
            .on_action(cx.listener(|f, _: &crate::editor::Redo, _, cx| f.undo(true, cx)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(TextFieldEvent::Cancel)))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(TextFieldEvent::Submit { shift: false })))
            .on_action(cx.listener(|f, _: &ShiftSubmit, _, cx| {
                if f.multi() {
                    f.edit(EditKind::Typing, |b| { b.insert("\n"); true }, cx)
                } else {
                    cx.emit(TextFieldEvent::Submit { shift: true })
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(TextField::on_press))
            .when(self.edit_menu, |d| d.on_mouse_down(MouseButton::Right, cx.listener(TextField::open_menu)))
            .child(content)
            .when_some(self.menu_at.filter(|_| self.edit_menu), |d, at| d.child(self.menu(at, cx)))
            // The input method's handle on the field, the drag's window-wide
            // listeners, and keeping the caret in view once laid out.
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        if dragging {
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |f, cx| match ev.pressed_button {
                                        Some(MouseButton::Left) => f.drag_to(ev.position, cx),
                                        _ => f.drag = None,
                                    });
                                }
                            });
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                                    e.update(cx, |f, cx| {
                                        f.drag_to(ev.position, cx);
                                        f.drag = None;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                        entity.update(cx, |f, cx| f.after_layout(bounds, cx));
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when(self.multi(), |d| d.min_h(px(lh)))
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        // A secret's stars: one byte for each of its characters, so the
        // ranges are the same.
        let shown = self.shown_text();
        let t = shown.as_str();
        let r = clamp_range(t, from16(t, range.start)..from16(t, range.end));
        actual.replace(to16(t, r.start)..to16(t, r.end));
        Some(t[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let t = &self.buf.text;
        let r = self.buf.range();
        Some(UTF16Selection {
            range: to16(t, r.start)..to16(t, r.end),
            reversed: self.buf.caret < self.buf.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let t = &self.buf.text;
        let r = live_marked(t, self.marked.clone())?;
        Some(to16(t, r.start)..to16(t, r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            cx.notify();
        }
    }

    /// Final text: typing, a composition's commit, an accent, dictation, a
    /// text replacement.
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.accept(text);
        let t = &self.buf.text;
        let composing = live_marked(t, self.marked.clone());
        let typed = self.jk && composing.is_none() && range.is_none();
        let now = cx.background_executor().now();
        if let Some((before, after, at)) = self.j.take().filter(|_| typed && text == "k")
            && after == self.buf
            && now.saturating_duration_since(at) <= learning_skills_core::editor::vim::JK_TIMEOUT
        {
            // Taken back whole: the `j` may have replaced a selection.
            self.buf = before;
            self.history.break_run();
            self.active();
            // Its `j` was never told: to the hosts nothing changed.
            if std::mem::take(&mut self.j_untold) {
                self.j_timer = None;
            } else {
                self.changed(cx);
            }
            cx.emit(JkTyped);
            cx.notify();
            return;
        }
        let target = composing
            .clone()
            .or_else(|| range.map(|r| clamp_range(t, from16(t, r.start)..from16(t, r.end))))
            .unwrap_or_else(|| self.buf.range());
        let before = self.buf.clone();
        // A commit joins the composition's undo step.
        if composing.is_none() {
            self.history.record(EditKind::Typing, &before, Instant::now());
        }
        self.buf.replace(target, &text);
        self.marked = None;
        self.target_x = None;
        self.active();
        let held = typed && text == "j" && self.buf.text != before.text;
        if held {
            self.hold_j(cx);
        } else if self.buf.text != before.text {
            self.changed(cx);
        }
        if typed && text == "j" {
            self.j = Some((before, self.buf.clone(), now));
        }
        cx.notify();
    }

    /// A composition in progress: in the text, underlined.
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.accept(text);
        let t = &self.buf.text;
        let composing = live_marked(t, self.marked.clone());
        let target = composing
            .clone()
            .or_else(|| range.map(|r| clamp_range(t, from16(t, r.start)..from16(t, r.end))))
            .unwrap_or_else(|| self.buf.range());
        if composing.is_none() {
            self.history.record(EditKind::Typing, &self.buf.clone(), Instant::now());
        }
        let start = target.start;
        self.buf.replace(target, &text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if let Some(ns) = new_sel {
            let t = &self.buf.text;
            let base = to16(t, start);
            let (a, b) = (from16(t, base + ns.start), from16(t, base + ns.end));
            self.buf.anchor = a;
            self.buf.caret = b;
        }
        self.active();
        self.changed(cx);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let t = &self.buf.text;
        let r = clamp_range(t, from16(t, range.start)..from16(t, range.end));
        let cache = self.cache.borrow();
        let l = cache.get(&ID)?;
        let a = l.position_for(r.start);
        let b = l.position_for(r.end);
        Some(Bounds::from_corners(a, point(b.x.max(a.x), b.y + l.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let o = self.offset_at(p);
        Some(to16(&self.buf.text, o))
    }
}

#[cfg(test)]
mod tests {
    use super::{Buffer, EditKind, History, single_line};
    use std::time::{Duration, Instant};

    fn at(text: &str, caret: usize) -> Buffer {
        Buffer { text: text.into(), anchor: caret, caret }
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut b = Buffer::new("hello");
        b.insert("!");
        assert_eq!((b.text.as_str(), b.caret), ("hello!", 6));
        b.select(0..5);
        b.insert("caf\u{e9}");
        assert_eq!((b.text.as_str(), b.caret, b.anchor), ("caf\u{e9}!", 5, 5));
    }

    #[test]
    fn arrows_step_by_grapheme_and_collapse_selections() {
        let mut b = at("a\u{1f44d}\u{1f3fd}b", 9);
        b.left(false);
        assert_eq!(b.caret, 1);
        b.right(true);
        assert_eq!((b.anchor, b.caret), (1, 9));
        b.left(false); // collapses to the start
        assert_eq!((b.anchor, b.caret), (1, 1));
        b.right(true);
        b.right(false); // collapses to the end
        assert_eq!((b.anchor, b.caret), (9, 9));
    }

    #[test]
    fn word_motions() {
        let mut b = at("caf\u{e9} au lait", 0);
        b.word_right(false);
        assert_eq!(b.caret, 5);
        b.word_right(true);
        assert_eq!((b.anchor, b.caret), (5, 8));
        b.word_left(false); // from the selection's start
        assert_eq!(b.caret, 0);
    }

    #[test]
    fn deleting() {
        let mut b = at("a\u{1f1f3}\u{1f1f1}", 9);
        assert!(b.backspace());
        assert_eq!(b.text, "a");
        assert!(b.backspace());
        assert!(!b.backspace()); // nothing left
        let mut b = at("hello world", 0);
        assert!(b.delete());
        assert_eq!(b.text, "ello world");
        let mut b = at("hello big world", 15);
        assert!(b.delete_word_back());
        assert_eq!(b.text, "hello big ");
        assert!(b.delete_back_to(0));
        assert_eq!((b.text.as_str(), b.caret), ("", 0));
        assert!(!b.delete_back_to(0));
        // With a selection, every delete takes the selection.
        let mut b = Buffer::new("abcdef");
        b.select(1..3);
        assert!(b.delete_word_back());
        assert_eq!(b.text, "adef");
    }

    #[test]
    fn offsets_from_outside_are_clamped() {
        let mut b = Buffer::new("\u{4f60}\u{597d}");
        b.move_to(4, false); // inside 好: floored to its start
        assert_eq!(b.caret, 3);
        b.move_to(99, false);
        assert_eq!(b.caret, 6);
        b.replace(1..99, "x"); // 1 is inside 你: floored
        assert_eq!(b.text, "x");
        b.select(std::ops::Range { start: 5, end: 2 }); // reversed on purpose
        assert_eq!(b.range(), 1..1);
    }

    #[test]
    fn one_line_text_loses_its_newlines() {
        assert_eq!(single_line("a\nb\r\nc\n"), "abc");
        assert_eq!(single_line("plain"), "plain");
    }

    #[test]
    fn history_joins_a_run_of_typing() {
        let mut h = History::default();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let (a, b, c) = (Buffer::new(""), Buffer::new("h"), Buffer::new("hi"));
        h.record(EditKind::Typing, &a, ms(0));
        h.record(EditKind::Typing, &b, ms(100)); // joins
        assert_eq!(h.undo.len(), 1);
        h.record(EditKind::Deleting, &c, ms(200)); // a new kind: a new step
        assert_eq!(h.undo.len(), 2);
        h.record(EditKind::Deleting, &b, ms(5000)); // too late to join
        assert_eq!(h.undo.len(), 3);
        h.break_run();
        h.record(EditKind::Deleting, &a, ms(5010)); // after a move
        assert_eq!(h.undo.len(), 4);
        // Undo and redo walk the steps.
        let now = Buffer::new("x");
        let prev = h.undo(&now).unwrap();
        assert_eq!(prev, a);
        assert_eq!(h.redo(&prev).unwrap(), now);
        // A new edit drops what could be redone.
        let _ = h.undo(&now);
        h.record(EditKind::Other, &now, ms(6000));
        assert!(h.redo.is_empty());
    }
}

/// A secret field (OpenRouter's key) gives macOS stars, never its text:
/// input methods, dictation and accessibility ask through
/// `text_for_range`. Cut copies nothing, as Copy doesn't.
#[cfg(all(test, feature = "openrouter"))]
mod secret_tests {
    use super::{Cut, SelectAll, TextField};
    use gpui::{ClipboardItem, EntityInputHandler, Focusable, TestAppContext};

    const KEY: &str = "sk-or-v1-0000madeup7777secretfield4F2A";

    #[gpui::test]
    fn a_secret_field_never_hands_out_its_text(cx: &mut TestAppContext) {
        cx.update(super::init);
        let (field, cx) = cx.add_window_view(|_, cx| TextField::new(cx).secret());
        let told = field.update_in(cx, |f, window, cx| {
            f.set_text(KEY, cx);
            let mut actual = None;
            f.text_for_range(0..KEY.len(), &mut actual, window, cx).unwrap()
        });
        assert_eq!(told, "*".repeat(KEY.len()));
        assert!(!told.chars().any(|c| c != '*'), "{told}");
        // Cut, like Copy, leaves the clipboard as it was (and the text goes).
        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("before".into())));
        field.update_in(cx, |f, window, cx| window.focus(&f.focus_handle(cx), cx));
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Cut);
        cx.run_until_parked();
        let clip = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(clip.as_deref(), Some("before"));
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "");
    }
}

/// The one focus ring (consistency item 20, decided for the owner): a
/// framed field with the keys has its 1pt border in the ring colour and a
/// 1pt ring outside it, as the sign-in field had it, 2pt in all, without
/// moving its text. Buttons get none, as on macOS. The outer ring is
/// `shadow::focus` (Ink's is a soft glow).
pub fn ring<E: Styled>(e: E, focused: bool) -> E {
    if focused { e.border_color(super::color::ring()).shadow(super::shadow::focus()) } else { e }
}

/// `field` has the keys.
pub fn has_keys(field: &Entity<TextField>, window: &Window, cx: &App) -> bool {
    field.read(cx).focus.is_focused(window)
}
