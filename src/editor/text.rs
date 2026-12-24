//! Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT
//!
//! Custom GPUI element that shapes, measures and paints one block's text.
//! Writes a `TextLayout` to a shared cache so the editor can hit-test and
//! position the caret precisely.
//!
//! Scoped port of Quiet.md's RichTextElement. Drops inline objects (math,
//! buttons, files, docs, reminders, notes), bidi, IME marked range,
//! comments, spelling, find marks, vim block caret, CJK face switching,
//! letter-spacing, justify, ellipsis, letter-wise horizontal scroll, and
//! hashtag parsing. Only what the current editor actually needs.

use crate::design::color;
use gpui::*;
use learning_skills_core::{BlockId, RichText};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

pub type LayoutCache = Rc<RefCell<HashMap<BlockId, TextLayout>>>;

pub fn new_cache() -> LayoutCache {
    Rc::new(RefCell::new(HashMap::new()))
}

/// One visual (wrapped) row of a block.
#[derive(Clone, Debug)]
pub struct Row {
    /// Byte range in the block text (block offsets, not line-local). The
    /// `\n` ending a hard line is in no row: the offset just before it is
    /// the end of that line's last row.
    pub range: Range<usize>,
    /// Index of the hard line (`TextLayout::lines`) the row belongs to: a
    /// block splits into hard lines at each `\n` (code blocks, soft breaks).
    pub hard: usize,
    /// Top of the row relative to the element origin.
    pub y: Pixels,
    /// Row height.
    pub h: Pixels,
    /// Left x in the unwrapped hard-line layout — the start of this row's slice.
    pub x0: Pixels,
    /// Right x of the row's content in the unwrapped layout.
    pub x1: Pixels,
}

pub struct TextLayout {
    pub bounds: Bounds<Pixels>,
    /// Each hard line with its first byte's offset in the block. GPUI's
    /// `shape_text` lays out each `\n`-separated line on its own, indexed
    /// from 0: convert with `to_local` / `to_block`.
    pub lines: Vec<(usize, WrappedLine)>,
    pub rows: Vec<Row>,
    pub line_height: Pixels,
}

impl TextLayout {
    /// Caret position (top-left of the 2pt bar) for byte offset `index`.
    pub fn position_for(&self, index: usize) -> Point<Pixels> {
        let Some(ri) = self.row_for(index) else { return self.bounds.origin };
        self.position_in_row(ri, index)
    }

    fn position_in_row(&self, ri: usize, index: usize) -> Point<Pixels> {
        let r = &self.rows[ri];
        let (start, line) = &self.lines[r.hard];
        let x = line.unwrapped_layout.x_for_index(to_local(*start, index)) - r.x0;
        point(self.bounds.left() + x, self.bounds.top() + r.y)
    }

    /// Row index for byte offset `index` (see `row_index`).
    pub fn row_for(&self, index: usize) -> Option<usize> {
        row_index(&self.rows, index)
    }

    /// The caret's row: as `row_for`, but a caret at a wrap point placed
    /// as the end of the row above (`at_row_end`) is on that row.
    pub fn row_for_caret(&self, index: usize, at_row_end: bool) -> Option<usize> {
        caret_row(&self.rows, index, at_row_end)
    }

    /// Caret position for `index`, on the row `row_for_caret` picks.
    pub fn caret_position(&self, index: usize, at_row_end: bool) -> Point<Pixels> {
        let Some(ri) = self.row_for_caret(index, at_row_end) else { return self.bounds.origin };
        self.position_in_row(ri, index)
    }

    pub fn index_for(&self, p: Point<Pixels>) -> usize {
        self.caret_for(p).0
    }

    /// Closest byte offset for a window-space point; bool = "at row end",
    /// so the caret draws at the end of the wrapped row rather than the
    /// start of the next one (same offset, different visual spot).
    pub fn caret_for(&self, p: Point<Pixels>) -> (usize, bool) {
        if self.rows.is_empty() {
            return (0, false);
        }
        let local_y = p.y - self.bounds.top();
        let ri = if local_y < px(0.) {
            0
        } else {
            self.rows
                .iter()
                .position(|r| local_y < r.y + r.h)
                .unwrap_or(self.rows.len() - 1)
        };
        self.caret_in_row(ri, p.x)
    }

    fn caret_in_row(&self, ri: usize, window_x: Pixels) -> (usize, bool) {
        let r = &self.rows[ri];
        let (start, line) = &self.lines[r.hard];
        let x = window_x - self.bounds.left() + r.x0;
        let local = line.unwrapped_layout.closest_index_for_x(x.max(px(0.)));
        let ix = to_block(*start, local).clamp(r.range.start, r.range.end);
        (ix, self.row_wraps(ri) && ix == r.range.end)
    }

    /// Row `ri` is followed by another row of the same hard line.
    pub fn row_wraps(&self, ri: usize) -> bool {
        matches!((self.rows.get(ri), self.rows.get(ri + 1)),
            (Some(r), Some(n)) if r.hard == n.hard)
    }

    /// Rectangles covering `range` in window coords, one per row. A row
    /// whose line's `\n` is selected too gets a sliver past its end, so an
    /// empty line in the selection still shows.
    pub fn rects_for(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = vec![];
        for (ri, row) in self.rows.iter().enumerate() {
            let last_of_hard = self.rows.get(ri + 1).is_none_or(|n| n.hard != row.hard);
            let Some((a, b, sliver)) = row_selection(row.range.clone(), last_of_hard, &range) else {
                continue;
            };
            let (start, line) = &self.lines[row.hard];
            let xa = line.unwrapped_layout.x_for_index(to_local(*start, a)) - row.x0;
            let mut xb = line.unwrapped_layout.x_for_index(to_local(*start, b)) - row.x0;
            if sliver {
                xb += px(NEWLINE_SLIVER);
            }
            let top = self.bounds.top() + row.y;
            out.push(Bounds::from_corners(
                point(self.bounds.left() + xa, top),
                point(self.bounds.left() + xb, top + self.line_height),
            ));
        }
        out
    }
}

/// How wide a selected `\n` shows, past its line's end.
const NEWLINE_SLIVER: f32 = 5.;

/// Block offset → index in the hard line starting at `start`.
fn to_local(start: usize, index: usize) -> usize {
    index.saturating_sub(start)
}

/// Index in the hard line starting at `start` → block offset.
fn to_block(start: usize, local: usize) -> usize {
    start + local
}

/// Each hard line's first byte in the block, from the lines' lengths: each
/// line starts after the previous one and its `\n`.
fn line_starts(lens: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut next = 0;
    lens.into_iter()
        .map(|len| {
            let start = next;
            next = start + len + 1;
            start
        })
        .collect()
}

/// The rows of one block. `lines` holds, per hard line, its start in the
/// block and its rows' line-local starts with their left x, closed by the
/// line's length and width. Ranges come out as block offsets; a
/// placeholder's rows carry none (0..0).
fn build_rows(lines: &[(usize, Vec<(usize, Pixels)>)], lh: Pixels, placeholder: bool) -> Vec<Row> {
    let mut rows = vec![];
    let mut y = px(0.);
    for (hi, (start, starts)) in lines.iter().enumerate() {
        for w in starts.windows(2) {
            let (a, xa) = w[0];
            let (b, xb) = w[1];
            let range = if placeholder { 0..0 } else { to_block(*start, a)..to_block(*start, b) };
            rows.push(Row { range, hard: hi, y, h: lh, x0: xa, x1: xb });
            y += lh;
        }
    }
    rows
}

/// The row for block offset `index`. A wrap boundary goes to the row it
/// starts (caret after a wrap goes down); a line's end, the offset just
/// before its `\n`, stays on that line's last row rather than the next
/// line's first. Past the end: the last row.
fn row_index(rows: &[Row], index: usize) -> Option<usize> {
    for (i, r) in rows.iter().enumerate() {
        let last_of_hard = rows.get(i + 1).is_none_or(|n| n.hard != r.hard);
        if index >= r.range.start && (index < r.range.end || (last_of_hard && index == r.range.end)) {
            return Some(i);
        }
    }
    rows.len().checked_sub(1)
}

/// The caret's row (see `TextLayout::row_for_caret`): with `at_row_end`,
/// the wrapped row ending at `index` if there is one.
fn caret_row(rows: &[Row], index: usize, at_row_end: bool) -> Option<usize> {
    if at_row_end
        && let Some(i) = rows.iter().enumerate().position(|(i, r)| {
            r.range.end == index && rows.get(i + 1).is_some_and(|n| n.hard == r.hard)
        })
    {
        return Some(i);
    }
    row_index(rows, index)
}

/// The part of a row a selection covers: `(from, to, sliver)` in block
/// offsets, or `None` if it misses the row. `sliver`: the selection goes on
/// past this row's line (its `\n` is selected). An empty row fully inside
/// the selection still counts (from == to, with a sliver).
fn row_selection(row: Range<usize>, last_of_hard: bool, sel: &Range<usize>) -> Option<(usize, usize, bool)> {
    let a = sel.start.max(row.start);
    let b = sel.end.min(row.end);
    if a > b || (a == b && !(sel.start <= row.start && sel.end > row.end)) {
        return None;
    }
    Some((a, b, last_of_hard && sel.end > row.end))
}

/// Each wrapped row's first byte and its left x in the hard line's layout.
fn row_starts(line: &WrappedLine) -> Vec<(usize, Pixels)> {
    let layout = &line.unwrapped_layout;
    let mut out = vec![(0, px(0.))];
    for b in line.wrap_boundaries() {
        let g = &layout.runs[b.run_ix].glyphs[b.glyph_ix];
        out.push((g.index, g.position.x));
    }
    out
}

#[derive(Clone)]
pub struct TextSpec {
    pub size: f32,
    pub line_height: f32,
    pub weight: FontWeight,
    pub color: Hsla,
    pub mono: bool,
    /// The family of text that isn't code (`Look::font`).
    pub font: BodyFont,
    /// The heading level, for a heading.
    pub heading: Option<u8>,
    /// A code block's syntax colours, over the whole text; `None` draws
    /// it in `color`. Only colours change: offsets, caret, selection and
    /// the input method see the same text.
    pub highlights: Option<crate::highlight::Highlights>,
    /// Web addresses in the text are links (`links::web_addresses`): in a
    /// note or a reply, not in code or a text field.
    pub web: bool,
}

/// The note's body text: size and line height (about 1.6), the one place
/// to change them. Everything else (headings, code, block spacing, the
/// list's row heights) follows from these or from layout.
pub const BODY_SIZE: f32 = 15.;
pub const BODY_LINE: f32 = 24.;
/// Code (blocks and the agent panel's): SF Mono runs large next to SF
/// text, so two points smaller, on a tighter line.
pub const CODE_SIZE: f32 = BODY_SIZE - 2.;
pub const CODE_LINE: f32 = BODY_LINE - 4.;
/// The agent panel's replies (`TextSpec::compact`): a step down from the
/// note's body, headings in the same proportion to it as before.
pub const COMPACT_SIZE: f32 = BODY_SIZE - 1.;
pub const COMPACT_LINE: f32 = BODY_LINE - 2.;

/// Headings: (size, line height) for h1, h2, h3 and below.
const HEADINGS: [(f32, f32); 3] = [(26., 32.), (21., 28.), (17., 24.)];

/// The note's text size (the Editor settings): the body's size; headings,
/// code and line heights scale with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
    Larger,
}

impl TextSize {
    pub fn body(self) -> f32 {
        match self {
            TextSize::Small => 14.,
            TextSize::Default => BODY_SIZE,
            TextSize::Large => 17.,
            TextSize::Larger => 19.,
        }
    }
}

/// The note's font for everything but code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyFont {
    /// San Francisco.
    #[default]
    System,
    /// New York.
    Serif,
    /// SF Mono.
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spacing {
    Compact,
    #[default]
    Default,
    Relaxed,
}

impl Spacing {
    fn factor(self) -> f32 {
        match self {
            Spacing::Compact => 0.85,
            Spacing::Default => 1.,
            Spacing::Relaxed => 1.2,
        }
    }
}

/// How the note's text looks (the Editor settings). The agent panel's
/// text (`TextSpec::compact`) keeps its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub size: TextSize,
    pub font: BodyFont,
    pub spacing: Spacing,
    /// Long code lines wrap instead of scrolling sideways.
    pub code_wrap: bool,
}

thread_local! {
    static LOOK: std::cell::Cell<Look> = const { std::cell::Cell::new(Look { size: TextSize::Default, font: BodyFont::System, spacing: Spacing::Default, code_wrap: false }) };
}

/// The look the note is drawn with now.
pub fn look() -> Look {
    LOOK.with(|l| l.get())
}

/// Draw the note with `l` from now on (`Editor::set_look` lays it out
/// again).
pub fn set_look(l: Look) {
    LOOK.with(|c| c.set(l));
}

/// A size and line height at the look's size and spacing.
fn scaled(size: f32, line: f32) -> (f32, f32) {
    let l = look();
    let k = l.size.body() / BODY_SIZE;
    ((size * k).round(), (line * k * l.spacing.factor()).round())
}

/// The body's line height as the note is drawn now.
pub fn body_line() -> f32 {
    scaled(BODY_SIZE, BODY_LINE).1
}

/// The body's size as the note is drawn now.
pub fn body_size() -> f32 {
    scaled(BODY_SIZE, BODY_LINE).0
}
/// The agent panel's headings.
const COMPACT_HEADINGS: [(f32, f32); 3] = [(18., 26.), (16., 24.), (15., 22.)];

impl TextSpec {
    pub fn body(color: Hsla) -> Self {
        let (size, line_height) = scaled(BODY_SIZE, BODY_LINE);
        Self {
            size,
            line_height,
            weight: FontWeight::NORMAL,
            color,
            mono: false,
            font: look().font,
            heading: None,
            highlights: None,
            web: true,
        }
    }

    pub fn heading(level: u8, color: Hsla) -> Self {
        let (size, line_height) = HEADINGS[(level.clamp(1, 3) - 1) as usize];
        let (size, line_height) = scaled(size, line_height);
        Self {
            size,
            line_height,
            weight: FontWeight::SEMIBOLD,
            color,
            mono: false,
            font: look().font,
            heading: Some(level),
            highlights: None,
            web: true,
        }
    }

    /// The compact size (the agent panel's replies): body and code a step
    /// down, headings h1 18, h2 16, h3 and below 15.
    pub fn compact(mut self) -> Self {
        (self.size, self.line_height) = match self.heading {
            Some(level) => COMPACT_HEADINGS[(level.clamp(1, 3) - 1) as usize],
            None if self.mono => (CODE_SIZE, CODE_LINE),
            None => (COMPACT_SIZE, COMPACT_LINE),
        };
        self.font = BodyFont::System;
        self
    }

    pub fn mono(color: Hsla) -> Self {
        let (size, line_height) = scaled(CODE_SIZE, CODE_LINE);
        Self {
            size,
            line_height,
            weight: FontWeight::NORMAL,
            color,
            mono: true,
            font: look().font,
            heading: None,
            highlights: None,
            web: false,
        }
    }
}

pub struct RichTextElement {
    pub id: BlockId,
    pub text: RichText,
    pub spec: TextSpec,
    pub cache: LayoutCache,
    pub caret: Option<usize>,
    pub selection: Option<Range<usize>>,
    pub show_caret: bool,
    /// The caret is at the end of the row above a wrap point, not the start
    /// of the next (same offset).
    pub caret_at_row_end: bool,
    pub placeholder: Option<SharedString>,
    pub placeholder_color: Hsla,
    /// The input method's composition in this block: underlined.
    pub marked: Option<Range<usize>>,
    /// Lines don't wrap: the element is as wide as its longest line (at
    /// least its container), for a code block that scrolls sideways.
    pub nowrap: bool,
    /// As wide as its text (at most its container, where it wraps), not
    /// the container: a table cell's text can then sit centred or right.
    pub fit: bool,
    /// The selection's fill: `color::selection()`, unless the text sits on
    /// a fill already (a table's header row).
    pub selection_color: Option<Hsla>,
    /// Misspelled words: a red wavy line under each. Painted over the
    /// laid-out text, so marks coming and going never lay it out again.
    pub misspelled: Vec<Range<usize>>,
    /// Vim's Normal-mode caret: a block as wide as the character under
    /// it, not the bar.
    pub block_caret: bool,
    /// Vim's search matches: tinted under the text.
    pub search_hits: Vec<Range<usize>>,
}

/// Layout state stashed between `request_layout` and `prepaint`.
pub struct Prepared {
    lines: Vec<WrappedLine>,
    wrap_width: Option<Pixels>,
    line_height: Pixels,
    height: Pixels,
    width: Pixels,
}

/// The family `spec`'s text is drawn in (code's runs are always mono).
pub fn family(spec: &TextSpec) -> SharedString {
    match (spec.mono, spec.font) {
        (true, _) | (false, BodyFont::Mono) => crate::fonts::mono(),
        (false, BodyFont::Serif) => crate::fonts::serif(),
        (false, BodyFont::System) => crate::fonts::BODY.into(),
    }
}

pub(super) fn build_runs(text: &RichText, spec: &TextSpec) -> Vec<TextRun> {
    let mono_family = crate::fonts::mono();
    let base_family = family(spec);
    // Emoji only: other scripts (Chinese included) go to the system's own
    // fallback for the font, as in other Mac apps.
    let font = |family: SharedString, weight, italic| Font {
        family,
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Apple Color Emoji".into()])),
        weight,
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
    };
    if text.text.is_empty() {
        return vec![];
    }
    // Syntax colours, if they're for this text (they always should be:
    // they're cached by its hash), else none.
    let hl = spec
        .highlights
        .as_deref()
        .filter(|h| h.last().is_some_and(|(r, _)| r.end == text.text.len()))
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // One TextRun per styled run, split where a syntax colour changes.
    // Bold / italic ride the font; inline code swaps to mono;
    // strikethrough / underline attach directly.
    let mut pieces: Vec<(std::ops::Range<usize>, Hsla, &learning_skills_core::Marks, bool)> = Vec::new();
    let mut j = 0;
    // And where a web address written out starts or ends.
    let webs = if spec.web { learning_skills_core::links::web_addresses(text) } else { Vec::new() };
    let mut w = 0;
    for (range, m) in text.spans() {
        let mut at = range.start;
        while at < range.end {
            while j < hl.len() && hl[j].0.end <= at {
                j += 1;
            }
            let (end, c) = match hl.get(j) {
                Some((r, c)) if r.start <= at => (r.end.min(range.end), *c),
                next => (next.map_or(range.end, |(r, _)| r.start.min(range.end)), spec.color),
            };
            while w < webs.len() && webs[w].end <= at {
                w += 1;
            }
            let (end, web) = match webs.get(w) {
                Some(r) if r.start <= at => (end.min(r.end), true),
                next => (next.map_or(end, |r| end.min(r.start)), false),
            };
            pieces.push((at..end, c, m, web));
            at = end;
        }
    }
    pieces
        .into_iter()
        .map(|(range, colour, m, web)| {
            let weight = if m.bold { FontWeight::BOLD } else { spec.weight };
            // A note link: the link colour, underlined so it doesn't rest
            // on colour alone (dimmed, with no line, when its note doesn't
            // exist).
            let note = m.link.as_deref().filter(|u| u.starts_with(learning_skills_core::links::PREFIX));
            let colour = match note {
                Some(u) if super::wikilink::exists(u) => crate::design::color::link(),
                Some(_) => crate::design::color::link_broken(),
                None => colour,
            };
            // A link's underline in its own colour, so it reads as a link
            // and not as underlined text; underlined text's in its own.
            let live_note = note.is_some_and(super::wikilink::exists);
            let link_line = web || m.link.is_some() && (note.is_none() || live_note);
            let underline = (m.underline || link_line).then(|| UnderlineStyle {
                thickness: px(1.),
                color: (link_line && !m.underline).then(crate::design::color::link_underline),
                wavy: false,
            });
            let family = if m.code {
                mono_family.clone()
            } else {
                base_family.clone()
            };
            // Inline code's background is painted under the text, rounded
            // (`paint_code_backgrounds`), not a run's square one.
            TextRun {
                len: range.end - range.start,
                font: font(family, weight, m.italic),
                color: colour,
                background_color: None,
                underline,
                strikethrough: m.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
            }
        })
        .collect()
}

impl Element for RichTextElement {
    type RequestLayoutState = Rc<RefCell<Option<Prepared>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state: Rc<RefCell<Option<Prepared>>> = Rc::new(RefCell::new(None));
        let font_size = px(self.spec.size);
        let line_height = px(self.spec.line_height);
        let is_placeholder = self.text.is_empty();
        let (text_s, runs) = if is_placeholder {
            match &self.placeholder {
                Some(ph) => {
                    let mut spec = self.spec.clone();
                    spec.color = self.placeholder_color;
                    spec.highlights = None;
                    let rt = RichText::plain(ph.to_string());
                    (SharedString::from(ph.to_string()), build_runs(&rt, &spec))
                }
                None => (SharedString::default(), vec![]),
            }
        } else {
            (SharedString::from(self.text.text.clone()), build_runs(&self.text, &self.spec))
        };
        let mut style = Style::default();
        if self.nowrap {
            // As wide as the longest line, and at least the container.
            style.min_size.width = relative(1.).into();
        } else if self.fit {
            style.max_size.width = relative(1.).into();
            style.min_size.width = px(2.).into();
        } else {
            style.size.width = relative(1.).into();
        }
        style.min_size.height = line_height.into();
        let nowrap = self.nowrap;
        let st = state.clone();
        let layout_id = _window.request_measured_layout(style, move |known, available, window, _cx| {
            let wrap_width = if nowrap {
                None
            } else {
                known.width.or(match available.width {
                    AvailableSpace::Definite(x) => Some(x),
                    _ => None,
                })
            };
            if let Some(p) = st.borrow().as_ref()
                && p.wrap_width == wrap_width
            {
                return size(known.width.unwrap_or(p.width), p.height);
            }
            let lines: Vec<WrappedLine> = window
                .text_system()
                .shape_text(text_s.clone(), font_size, &runs, wrap_width, None)
                .map(|v| v.into_iter().collect())
                .unwrap_or_default();
            let mut h = px(0.);
            let mut w = px(0.);
            for line in &lines {
                let rows = row_starts(line).len();
                h += line_height * rows as f32;
                w = w.max(line.width());
            }
            if lines.is_empty() {
                h = line_height;
            }
            *st.borrow_mut() = Some(Prepared { lines, wrap_width, line_height, height: h, width: w });
            size(known.width.unwrap_or(w), h)
        });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(p) = state.borrow_mut().take() else { return };
        let lh = p.line_height;
        let starts = line_starts(p.lines.iter().map(|l| l.len()));
        let row_starts: Vec<(usize, Vec<(usize, Pixels)>)> = p
            .lines
            .iter()
            .zip(&starts)
            .map(|(line, &start)| {
                let mut rs = row_starts(line);
                rs.push((line.len(), line.unwrapped_layout.width));
                (start, rs)
            })
            .collect();
        // Placeholder rows don't carry real text offsets.
        let rows = build_rows(&row_starts, lh, self.text.is_empty());
        let layout = TextLayout {
            bounds,
            lines: starts.into_iter().zip(p.lines).collect(),
            rows,
            line_height: lh,
        };
        self.cache.borrow_mut().insert(self.id, layout);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cache = self.cache.borrow();
        let Some(layout) = cache.get(&self.id) else { return };
        let lh = layout.line_height;

        // Inline code: a rounded tint under each code run, 2pt wider on
        // each side.
        if !self.text.is_empty() {
            for (range, m) in self.text.spans() {
                if !m.code || range.is_empty() {
                    continue;
                }
                for r in layout.rects_for(range) {
                    let r = Bounds::from_corners(
                        point(r.left() - px(2.), r.top() + px(1.)),
                        point(r.right() + px(2.), r.bottom() - px(1.)),
                    );
                    window.paint_quad(fill(r, color::code_fill()).corner_radii(px(4.)));
                }
            }
        }

        #[cfg(test)]
        if !self.search_hits.is_empty() {
            PAINTED_HITS.with_borrow_mut(|p| p.insert(self.id, self.search_hits.clone()));
        }
        for h in self.search_hits.iter().filter(|h| !h.is_empty() && h.end <= self.text.len()) {
            for r in layout.rects_for(h.clone()) {
                window.paint_quad(fill(r, color::search_match()).corner_radii(px(2.)));
            }
        }

        // Selection under text so glyphs read clearly over the muted fill.
        if let Some(sel) = &self.selection {
            if !sel.is_empty() {
                let c = self.selection_color.unwrap_or_else(color::selection);
                for r in layout.rects_for(sel.clone()) {
                    window.paint_quad(fill(r, c));
                }
            }
        }

        // Text — one call per hard line, from its first row's top. Rows are
        // all `lh` tall and stacked without gaps (`build_rows`), so GPUI's
        // uniform-height paint puts each row where the layout has it.
        let origin = bounds.origin;
        for (hi, (_, line)) in layout.lines.iter().enumerate() {
            let Some(top) = layout.rows.iter().find(|r| r.hard == hi).map(|r| r.y) else { continue };
            let _ = line.paint(origin + point(px(0.), top), lh, TextAlign::Left, Some(bounds), window, cx);
        }

        let font_h = px(self.spec.size * 1.18);
        // The composition: a 1pt underline in the text colour, under the
        // glyphs' box.
        if let Some(m) = self.marked.as_ref().filter(|m| !m.is_empty()) {
            for r in layout.rects_for(m.clone()) {
                let y = r.top() + (lh - font_h) / 2. + font_h - px(1.);
                window.paint_quad(fill(
                    Bounds::new(point(r.left(), y), size(r.size.width, px(1.))),
                    self.spec.color,
                ));
            }
        }

        // Misspelled words: a wavy line just under the glyphs' box.
        for m in self.misspelled.iter().filter(|m| !m.is_empty() && m.end <= self.text.len()) {
            for r in layout.rects_for(m.clone()) {
                let y = r.top() + (lh - font_h) / 2. + font_h - px(2.);
                window.paint_underline(
                    point(r.left(), y),
                    r.size.width,
                    &UnderlineStyle { thickness: px(1.), color: Some(color::spelling()), wavy: true },
                );
            }
        }

        // Caret over the glyphs.
        if self.show_caret {
            if let Some(c) = self.caret {
                let p = if self.text.is_empty() {
                    bounds.origin
                } else {
                    layout.caret_position(c, self.caret_at_row_end)
                };
                let top = p.y + (lh - font_h) / 2.;
                // It blinks where it's seen, and not in a composition.
                let seen = Bounds::new(point(p.x, top), size(px(2.), font_h)).intersects(&window.content_mask().bounds);
                let at = (window.current_view(), self.id.0, c, self.text.len(), self.block_caret);
                let on = !seen || self.marked.is_some() || crate::design::blink::shown(at, window, cx);
                #[cfg(test)]
                crate::design::blink::CARETS.with_borrow_mut(|c| c.push((at.0, at.1, on)));
                if !on {
                    return;
                }
                if self.block_caret {
                    // The character's width: to where the next one starts
                    // on the same row; an empty line or a line's end, a
                    // typical letter's.
                    let next = self.text.text[c.min(self.text.len())..]
                        .chars()
                        .next()
                        .filter(|&ch| ch != '\n')
                        .map(|ch| c + ch.len_utf8());
                    let w = next
                        .filter(|_| !self.text.is_empty())
                        .map(|n| layout.caret_position(n, false))
                        .filter(|q| (q.y - p.y).abs() < px(1.) && q.x > p.x)
                        .map_or(px(self.spec.size * 0.55), |q| q.x - p.x);
                    window.paint_quad(
                        fill(Bounds::new(point(p.x, top), size(w, font_h)), color::caret().opacity(0.35))
                            .corner_radii(px(1.)),
                    );
                } else {
                    window.paint_quad(
                        fill(
                            Bounds::new(point(p.x, top), size(px(2.), font_h)),
                            color::caret(),
                        )
                        .corner_radii(px(1.)),
                    );
                }
            }
        }
    }
}

/// Convenience for the editor view: find the (block, offset) at a window
/// point among a set of candidate blocks, picking the nearest one, and
/// whether it's at the end of a wrapped row (see `caret_for`). Returns
/// `None` if no candidate is in the cache yet (first paint).
pub fn hit_test(cache: &LayoutCache, p: Point<Pixels>, candidates: &[BlockId]) -> Option<(BlockId, usize, bool)> {
    let cache = cache.borrow();
    let mut best: Option<(f32, f32, BlockId)> = None;
    for id in candidates {
        let Some(l) = cache.get(id) else { continue };
        let b = l.bounds;
        let dy = if p.y < b.top() {
            f32::from(b.top() - p.y)
        } else if p.y > b.bottom() {
            f32::from(p.y - b.bottom())
        } else {
            0.
        };
        let dx = if p.x < b.left() {
            f32::from(b.left() - p.x)
        } else if p.x > b.right() {
            f32::from(p.x - b.right())
        } else {
            0.
        };
        let better = match best {
            None => true,
            Some((by, bx, _)) => dy < by || (dy == by && dx < bx),
        };
        if better {
            best = Some((dy, dx, *id));
        }
    }
    let (_, _, id) = best?;
    let l = cache.get(&id)?;
    let (offset, at_end) = l.caret_for(p);
    Some((id, offset, at_end))
}

// Tests only: the search matches each block or cell was painted with.
#[cfg(test)]
thread_local! {
    pub static PAINTED_HITS: std::cell::RefCell<std::collections::HashMap<learning_skills_core::BlockId, Vec<Range<usize>>>> = Default::default();
}

#[cfg(test)]
mod tests {
    use super::{Row, build_rows, caret_row, line_starts, row_index, row_selection, to_block, to_local};
    use gpui::{Pixels, px};

    #[test]
    fn syntax_colours_split_the_runs_and_cover_the_text() {
        use super::{TextSpec, build_runs};
        use gpui::Hsla;
        use learning_skills_core::RichText;
        let text = "let é = 1; // ☕";
        let mut rt = RichText::plain(text);
        // A bold mark across a colour boundary.
        rt.update_marks(2..8, |m| m.bold = true);
        let red: Hsla = gpui::rgb(0xff0000).into();
        let blue: Hsla = gpui::rgb(0x0000ff).into();
        let base: Hsla = gpui::rgb(0x777777).into();
        let mut spec = TextSpec::mono(base);
        let hl = vec![(0..3, red), (3..12, blue), (12..text.len(), red)];
        spec.highlights = Some(std::rc::Rc::new(hl));
        let runs = build_runs(&rt, &spec);
        let lens: Vec<usize> = runs.iter().map(|r| r.len).collect();
        assert_eq!(lens.iter().sum::<usize>(), text.len());
        assert_eq!(lens, [2, 1, 5, 4, text.len() - 12]);
        let colours: Vec<Hsla> = runs.iter().map(|r| r.color).collect();
        assert_eq!(colours, [red, red, blue, blue, red]);
        // Highlights for some other text are ignored: one plain colour.
        spec.highlights = Some(std::rc::Rc::new(vec![(0..3, red)]));
        assert!(build_runs(&rt, &spec).iter().all(|r| r.color == base));
    }

    /// A note link is underlined in `link_underline` (colour alone is
    /// below 3:1 against body text), like a web link; plain text isn't.
    #[test]
    fn note_links_are_underlined_like_web_links() {
        use super::{TextSpec, build_runs};
        use learning_skills_core::RichText;
        let mut rt = RichText::plain("see Left hand or the web");
        rt.update_marks(4..13, |m| m.link = Some("note:left-hand".into()));
        rt.update_marks(21..24, |m| m.link = Some("https://example.com".into()));
        let runs = build_runs(&rt, &TextSpec::mono(gpui::rgb(0x777777).into()));
        let lines: Vec<Option<gpui::Hsla>> = runs.iter().map(|r| r.underline.as_ref().and_then(|u| u.color)).collect();
        let line = Some(crate::design::color::link_underline());
        assert_eq!(lines, [None, line, None, line]);
    }

    // "ab\n\ncdef": line 0 "ab" (0..2, its \n at 2), line 1 empty (3, its
    // \n at 3), line 2 "cdef" (4..8).
    const TEXT: &str = "ab\n\ncdef";

    fn lens() -> Vec<usize> {
        TEXT.split('\n').map(str::len).collect()
    }

    /// The rows `prepaint` builds for TEXT, with "cdef" wrapped after "cd".
    fn rows() -> Vec<Row> {
        let starts = line_starts(lens());
        let x = |v: f32| -> Pixels { px(v) };
        let lines = vec![
            (starts[0], vec![(0, x(0.)), (2, x(20.))]),
            (starts[1], vec![(0, x(0.)), (0, x(0.))]),
            (starts[2], vec![(0, x(0.)), (2, x(20.)), (4, x(40.))]),
        ];
        build_rows(&lines, px(20.), false)
    }

    #[test]
    fn line_starts_count_each_newline() {
        assert_eq!(line_starts(lens()), vec![0, 3, 4]);
        assert_eq!(line_starts([5]), vec![0]);
        assert_eq!(line_starts([0, 0, 0]), vec![0, 1, 2]);
        // Each start is the byte after the previous \n.
        for (start, line) in line_starts(lens()).into_iter().zip(TEXT.split('\n')) {
            assert_eq!(&TEXT[start..start + line.len()], line);
        }
    }

    #[test]
    fn local_and_block_offsets_round_trip() {
        assert_eq!(to_local(4, 6), 2);
        assert_eq!(to_block(4, 2), 6);
        assert_eq!(to_local(4, 3), 0); // before the line: clamps to its start
        for start in [0, 3, 4] {
            for local in 0..5 {
                assert_eq!(to_local(start, to_block(start, local)), local);
            }
        }
    }

    #[test]
    fn rows_carry_block_offsets() {
        let ranges: Vec<_> = rows().iter().map(|r| (r.hard, r.range.clone())).collect();
        assert_eq!(ranges, vec![(0, 0..2), (1, 3..3), (2, 4..6), (2, 6..8)]);
        let ys: Vec<f32> = rows().iter().map(|r| f32::from(r.y)).collect();
        assert_eq!(ys, vec![0., 20., 40., 60.]);
    }

    #[test]
    fn offset_to_row() {
        let rows = rows();
        assert_eq!(row_index(&rows, 0), Some(0));
        assert_eq!(row_index(&rows, 1), Some(0));
        // Right at line 0's \n: the end of line 0, not the next line.
        assert_eq!(row_index(&rows, 2), Some(0));
        // The empty line, which is also right at its own \n.
        assert_eq!(row_index(&rows, 3), Some(1));
        assert_eq!(row_index(&rows, 4), Some(2));
        // A wrap boundary goes down to the row it starts.
        assert_eq!(row_index(&rows, 6), Some(3));
        assert_eq!(row_index(&rows, 8), Some(3));
        assert_eq!(row_index(&rows, 99), Some(3));
        assert_eq!(row_index(&[], 0), None);
    }

    #[test]
    fn placeholder_rows_have_no_offsets() {
        let rows = build_rows(&[(0, vec![(0, px(0.)), (5, px(50.))])], px(20.), true);
        assert_eq!(rows[0].range, 0..0);
    }

    #[test]
    fn selection_across_lines() {
        let rows = rows();
        let last = |i: usize| rows.get(i + 1).is_none_or(|n| n.hard != rows[i].hard);
        let cover = |sel: std::ops::Range<usize>| -> Vec<Option<(usize, usize, bool)>> {
            (0..rows.len()).map(|i| row_selection(rows[i].range.clone(), last(i), &sel)).collect()
        };
        // "b\n\nc": the end of line 0 with a sliver, the empty line as a
        // sliver, the start of line 2.
        assert_eq!(
            cover(1..5),
            vec![Some((1, 2, true)), Some((3, 3, true)), Some((4, 5, false)), None]
        );
        // Within one line: no sliver.
        assert_eq!(cover(0..2), vec![Some((0, 2, false)), None, None, None]);
        // Across the wrap in "cdef": no sliver (no \n there).
        assert_eq!(cover(5..7), vec![None, None, Some((5, 6, false)), Some((6, 7, false))]);
        // Ending right at the empty line: its row isn't covered.
        assert_eq!(cover(1..3)[1], None);
        assert_eq!(cover(1..3)[0], Some((1, 2, true)));
    }

    #[test]
    fn caret_at_a_wrap_point_can_belong_to_the_row_above() {
        // One hard line wrapped at 5 ("hello|world"), then a second line.
        let row = |range: std::ops::Range<usize>, hard: usize| Row {
            range,
            hard,
            y: px(0.),
            h: px(10.),
            x0: px(0.),
            x1: px(0.),
        };
        let rows = vec![row(0..5, 0), row(5..10, 0), row(11..14, 1)];
        assert_eq!(caret_row(&rows, 5, false), Some(1));
        assert_eq!(caret_row(&rows, 5, true), Some(0));
        // Not a wrap point (a hard line's end): the flag changes nothing.
        assert_eq!(caret_row(&rows, 10, true), Some(1));
        assert_eq!(caret_row(&rows, 3, true), Some(0));
    }
}
