//! A table in the note. Each cell's text is laid out, drawn and edited
//! like a paragraph's (`text::RichTextElement`, under the cell's own id),
//! so the caret, selections, marks, links, the input method and clicks
//! work in it; the core (`learning_skills_core::editor::cells`) does the
//! editing. Here: columns as wide as their text (80–360 pt) unless
//! dragged, the header row, a table wider than the page scrolling
//! sideways with the caret kept in view, selected cells, and dragging a
//! column's right edge. Around a table, on hover: a grip before the row
//! and above the column under the pointer (a menu of row or column
//! changes, for all the selected rows or columns), and, at its last column
//! or row, a + bar on the right or at the bottom that adds one.

use super::{render, text, Editor};
use crate::design::color;
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use crate::design::tooltip::Tipped;
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::editor::cells::{MAX_WIDTH, MIN_WIDTH};
use learning_skills_core::{Align, Block, BlockId, Pos, Table};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A cell's padding, sideways and up and down.
pub(super) const PAD_X: f32 = 10.;
pub(super) const PAD_Y: f32 = 6.;
/// The grab area on a column's right edge.
const EDGE_W: f32 = 7.;
const RADIUS: f32 = 6.;
/// Room left of a table for its rows' grips, above it for its columns',
/// and right and below for the + bars.
const GUTTER: f32 = 22.;
const ABOVE: f32 = 14.;
const PLUS: f32 = 18.;

/// A row's or a column's grip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Row(usize),
    Col(usize),
}

/// The part of a table the pointer was last over: a cell (row, column), a
/// grip, or a + bar (`row`: the one at the bottom).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Over {
    Cell(usize, usize),
    Grip(Grip),
    Plus { row: bool },
}

impl Over {
    fn shows(self, g: Grip) -> bool {
        match self {
            Over::Cell(r, c) => g == Grip::Row(r) || g == Grip::Col(c),
            Over::Grip(o) => g == o,
            Over::Plus { .. } => false,
        }
    }

    /// The + bar, in a table of `rows` × `cols`.
    fn shows_plus(self, row: bool, rows: usize, cols: usize) -> bool {
        self == Over::Plus { row } || self.shows(if row { Grip::Row(rows - 1) } else { Grip::Col(cols - 1) })
    }
}

/// A grip's menu, open.
#[derive(Clone, Copy, Debug)]
pub struct GripMenu {
    pub at: Point<Pixels>,
    pub table: BlockId,
    pub grip: Grip,
}

/// What a grip's menu does, to the selected rows or columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GripAct {
    InsertBefore,
    InsertAfter,
    MoveBack,
    MoveForward,
    Duplicate,
    Delete,
    Align(Align),
}

/// What the table part of the right-click menu does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableAct {
    ToggleHeader,
    Distribute,
    CopyMarkdown,
    Delete,
}

/// The editor's table state between frames.
#[derive(Default)]
pub struct Tables {
    /// Columns' widths worked out from their text, by table, with a hash
    /// of what they were worked out from.
    auto: RefCell<HashMap<BlockId, (u64, Vec<f32>)>>,
    /// Each table's sideways scroll.
    scroll: RefCell<HashMap<BlockId, ScrollHandle>>,
    /// A column's edge being dragged.
    pub resize: Option<ColResize>,
    /// A row's or column's grip menu, open.
    pub menu: Option<GripMenu>,
    /// How many have been opened (as `SpellState::menus`).
    pub menus: u64,
    /// What the pointer is over: that row's and column's grips show. It
    /// stays in the gaps between a cell and its grip, and goes when the
    /// pointer leaves the table and its gutters.
    over: Option<(BlockId, Over)>,
    /// Where the caret was when its table last scrolled to show it: the
    /// table scrolls again only when the caret moves.
    shown: Cell<Option<Pos>>,
}

/// A column's right edge, held.
#[derive(Clone, Debug)]
pub struct ColResize {
    pub table: BlockId,
    pub col: usize,
    start_x: Pixels,
    start_w: f32,
    /// Every column's width as it's drawn now.
    pub widths: Vec<f32>,
}

impl Tables {
    pub fn clear(&mut self) {
        self.auto.borrow_mut().clear();
        self.scroll.borrow_mut().clear();
        self.resize = None;
        self.menu = None;
        self.over = None;
        self.shown.set(None);
    }

    /// The text's look changed (`Editor::set_look`): columns are worked
    /// out again from their text.
    pub fn forget_widths(&self) {
        self.auto.borrow_mut().clear();
    }

    pub(super) fn scroll_handle(&self, id: BlockId) -> ScrollHandle {
        self.scroll.borrow_mut().entry(id).or_default().clone()
    }
}

/// Columns as wide as their widest line (with padding), 80–360 pt.
fn auto_widths(t: &Table, compact: bool, cx: &App) -> Vec<f32> {
    let ts = cx.text_system();
    let spec = if compact { text::TextSpec::body(color::page_text()).compact() } else { text::TextSpec::body(color::page_text()) };
    let size = px(spec.size);
    let family = text::family(&spec);
    let regular = ts.resolve_font(&font(family.clone()));
    let bold = ts.resolve_font(&Font { weight: FontWeight::SEMIBOLD, ..font(family) });
    let mono = ts.resolve_font(&font(crate::fonts::mono()));
    let mut w = vec![MIN_WIDTH; t.cols()];
    for (r, row) in t.rows.iter().enumerate() {
        let plain = if r == 0 && t.header { bold } else { regular };
        for (c, cell) in row.iter().enumerate().take(w.len()) {
            // Run by run (code is in the monospace font, with its tint's
            // edges), line by line.
            let mut line = 0f32;
            let mut widest = 0f32;
            for (range, m) in cell.text.spans() {
                let f = if m.code { mono } else if m.bold { bold } else { plain };
                if m.code {
                    line += 4.;
                }
                for ch in cell.text.text[range].chars() {
                    if ch == '\n' {
                        widest = widest.max(line);
                        line = 0.;
                    } else {
                        line += ts.advance(f, size, ch).map_or(spec.size * 0.6, |s| f32::from(s.width));
                    }
                }
            }
            widest = widest.max(line);
            // A little over, for italics and rounding.
            w[c] = w[c].max(widest * 1.03 + 2. * PAD_X + 4.);
        }
    }
    w.into_iter().map(|x| x.clamp(MIN_WIDTH, MAX_WIDTH)).collect()
}

fn hash_of(t: &Table, compact: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (t.cols(), t.header, compact).hash(&mut h);
    for c in t.rows.iter().flatten() {
        c.text.text.hash(&mut h);
    }
    h.finish()
}

impl Editor {
    /// The widths table `id` is drawn at: being dragged, set, or from its
    /// text.
    pub(super) fn table_widths(&self, id: BlockId, t: &Table, compact: bool, cx: &App) -> Vec<f32> {
        if let Some(r) = self.tables.resize.as_ref().filter(|r| r.table == id && r.widths.len() == t.cols()) {
            return r.widths.clone();
        }
        if let Some(w) = t.widths.as_ref().filter(|w| w.len() == t.cols()) {
            return w.clone();
        }
        let h = hash_of(t, compact);
        if let Some((k, w)) = self.tables.auto.borrow().get(&id)
            && *k == h
        {
            return w.clone();
        }
        let w = auto_widths(t, compact, cx);
        self.tables.auto.borrow_mut().insert(id, (h, w.clone()));
        w
    }

    /// Table block `i` (`b`), drawn.
    pub(super) fn table_element(&self, i: usize, b: &Block, t: &Table, look: render::Look, cx: &mut Context<Self>) -> AnyElement {
        let id = b.id;
        let (rows, cols) = (t.rows.len(), t.cols());
        let indent = b.depth as f32 * 20.;
        let half = text::body_line() / 4.;
        let tools = !look.read_only;
        let over = self.tables.over.filter(|(t, _)| *t == id).map(|(_, o)| o);
        let menu = self.tables.menu.filter(|m| m.table == id).map(|m| m.grip);
        // A grip shows for what's under the pointer, and while its menu is
        // open.
        let shows = |g: Grip| menu == Some(g) || over.is_some_and(|o| o.shows(g));
        // Editable: room around the table for its grips and + bars (the
        // grips' gutter in the page's margin).
        let base = div()
            .id(("block", id.0 as usize))
            .when(!tools, |d| d.w_full().mt(px(half)).mb(px(half)))
            .when(tools, |d| d.ml(px(-GUTTER)))
            .when(indent > 0., |d| d.ml(px(indent - if tools { GUTTER } else { 0. })));
        if rows == 0 || cols == 0 {
            return base.into_any_element();
        }
        let widths = self.table_widths(id, t, look.compact, cx);
        let total: f32 = widths.iter().sum::<f32>() + 2.;
        let f = &self.frame;
        let sel = f.sel;
        let cells = self.core.cells_rect().filter(|(ti, ..)| *ti == i);
        let mut grid = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(total))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(color::border());
        if tools {
            // The table with its gutters: out of it, no grips.
            grid = grid.child(
                div()
                    .id(("table-area", id.0 as usize))
                    .absolute()
                    .left(px(-GUTTER))
                    .top(px(-ABOVE))
                    .right(px(-PLUS))
                    .bottom(px(-PLUS))
                    .on_hover(cx.listener(move |ed, on: &bool, _, cx| {
                        if !on && ed.tables.over.is_some_and(|(t, _)| t == id) {
                            ed.tables.over = None;
                            cx.notify();
                        }
                    })),
            );
        }
        for (r, row) in t.rows.iter().enumerate() {
            let header = r == 0 && t.header;
            let mut line = div().relative().flex().flex_row().w_full();
            if tools {
                line = line.child(grip(id, Grip::Row(r), shows(Grip::Row(r)), cx));
            }
            for (c, cell) in row.iter().enumerate() {
                let align = t.col_aligns.get(c).copied().unwrap_or(Align::Left);
                let caret = match look.vim_caret {
                    Some(p) => (p.block == cell.id).then_some(p.offset),
                    None => sel.and_then(|s| (s.caret.block == cell.id && s.is_collapsed()).then_some(s.caret.offset)),
                };
                let in_rect = cells.as_ref().is_some_and(|(_, rr, cc)| rr.contains(&r) && cc.contains(&c));
                let selection = sel
                    .filter(|s| !in_rect && s.anchor.block == cell.id && s.caret.block == cell.id && !s.is_collapsed())
                    .map(|s| s.anchor.offset.min(s.caret.offset)..s.anchor.offset.max(s.caret.offset));
                let mut spec = text::TextSpec::body(color::page_text());
                if look.compact {
                    spec = spec.compact();
                }
                if header {
                    spec.weight = FontWeight::SEMIBOLD;
                }
                let rte = text::RichTextElement {
                    nowrap: false,
                    fit: true,
                    selection_color: header.then(color::selection_strong),
                    id: cell.id,
                    text: cell.text.clone(),
                    spec,
                    cache: self.text_cache.clone(),
                    caret,
                    selection,
                    show_caret: super::render::shows_caret(caret, &look),
                    caret_at_row_end: f.row_end && sel.is_some_and(|s| s.caret.block == cell.id),
                    placeholder: None,
                    placeholder_color: color::muted_foreground(),
                    marked: self.marked.as_ref().filter(|(b, _)| *b == cell.id).map(|(_, r)| r.clone()),
                    misspelled: self.misspelled(cell.id, None, &cell.text),
                    block_caret: look.vim_caret.is_some(),
                    search_hits: f.search.get(&cell.id).cloned().unwrap_or_default(),
                };
                let aligned: fn(Div) -> Div = match align {
                    Align::Center => |d| d.items_center(),
                    Align::Right => |d| d.items_end(),
                    _ => |d| d.items_start(),
                };
                let w = widths.get(c).copied().unwrap_or(MIN_WIDTH);
                let el = aligned(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(px(w))
                        .px(px(PAD_X))
                        .py(px(PAD_Y))
                        .border_color(color::border())
                        .when(c + 1 < cols, |d| d.border_r_1())
                        .when(r + 1 < rows, |d| d.border_b_1()),
                )
                .when(header, |d| d.bg(color::muted()))
                .when(header && c == 0, |d| d.rounded_tl(px(RADIUS - 1.)))
                .when(header && c + 1 == cols, |d| d.rounded_tr(px(RADIUS - 1.)))
                .when(in_rect, |d| d.bg(crate::design::alpha(color::primary(), 0.14)))
                .child(rte)
                .id(("table-cell", cell.id.0 as usize))
                .when(tools, |d| d.on_hover(entered(id, Over::Cell(r, c), cx)));
                line = line.child(el);
            }
            grid = grid.child(line);
        }
        // Each column's right edge: drag it to make the column wider or
        // narrower.
        if !look.read_only {
            let mut x = 1.;
            for (c, w) in widths.iter().enumerate() {
                x += w;
                let ws = widths.clone();
                let held = self.tables.resize.as_ref().is_some_and(|r| r.table == id && r.col == c);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("col-edge-{}-{c}", id.0)))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(x - EDGE_W / 2. - 1.))
                        .w(px(EDGE_W))
                        .flex()
                        .justify_center()
                        .cursor(CursorStyle::ResizeColumn)
                        .child(
                            div()
                                .w(px(2.))
                                .h_full()
                                .when(held, |d| d.bg(color::primary()))
                                .when(!held, |d| d.hover(|s| s.bg(crate::design::alpha(color::primary(), 0.6)))),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |ed, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                ed.tables.resize = Some(ColResize { table: id, col: c, start_x: ev.position.x, start_w: ws[c], widths: ws.clone() });
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        if tools {
            let mut x = 1.;
            for (c, w) in widths.iter().enumerate() {
                grid = grid.child(div().absolute().top(px(-ABOVE)).left(px(x)).w(px(*w)).h(px(ABOVE - 2.)).child(grip(id, Grip::Col(c), shows(Grip::Col(c)), cx)));
                x += w;
            }
            for row in [false, true] {
                let shown = over.is_some_and(|o| o.shows_plus(row, rows, cols));
                grid = grid.child(plus_bar(id, row, shown, cx));
            }
        }
        // Wider than the page: it scrolls sideways, the caret kept in view.
        let handle = self.tables.scroll_handle(id);
        if let Some(p) = sel.map(|s| s.caret)
            && let Some(at) = self.core.cell_at(p.block)
            && at.table == i
            && self.tables.shown.get() != Some(p)
        {
            self.tables.shown.set(Some(p));
            let view = f32::from(handle.bounds().size.width);
            if view > 0. {
                let x0: f32 = widths[..at.col.min(widths.len())].iter().sum();
                let x1 = x0 + widths.get(at.col).copied().unwrap_or(0.) + 2.;
                let off = -f32::from(handle.offset().x);
                let to = if x0 < off { Some(x0) } else if x1 > off + view { Some((x1 - view).min(x0)) } else { None };
                if let Some(to) = to {
                    handle.set_offset(point(px(-to.max(0.)), handle.offset().y));
                }
            }
        }
        // Its bar and fades over the table itself, clear of the grips and
        // the + bars (in the scroll area's padding while editing).
        let inset = if tools { Edges { top: ABOVE, right: PLUS, bottom: PLUS, left: GUTTER } } else { Edges::default() };
        base.child(
            crate::design::scroll::sideways(div().id(("table-scroll", id.0 as usize)))
                .debug_selector(move || format!("table-scroll-{}", id.0))
                .w_full()
                .track_scroll(&handle)
                .when(tools, |d| d.pl(px(GUTTER)).pt(px(ABOVE)).pr(px(PLUS)).pb(px(PLUS)))
                .child(grid),
        )
        .child(crate::design::scroll::bar_x(("table-bar", id.0 as usize), handle).inset(inset).fade(color::background()))
        .into_any_element()
    }

    /// The held column edge is at `x`: its column that much wider.
    pub(super) fn resize_column_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(r) = self.tables.resize.as_mut() else { return };
        let w = (r.start_w + f32::from(x - r.start_x)).clamp(MIN_WIDTH, MAX_WIDTH * 2.);
        if let Some(c) = r.widths.get_mut(r.col)
            && (*c - w).abs() > 0.25
        {
            *c = w;
            cx.notify();
        }
    }

    /// The edge let go: the width kept, as one undo step.
    pub(super) fn end_column_resize(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.tables.resize.take() else { return };
        if let Some(i) = self.core.doc.blocks.iter().position(|b| b.id == r.table) {
            let w = r.widths.get(r.col).copied().unwrap_or(r.start_w);
            if (w - r.start_w).abs() > 0.5 {
                self.core.table_set_width(i, r.col, w, &r.widths);
            }
        }
        cx.notify();
    }
}

/// The pointer came over `o` of table `id`: drawn again only if that's
/// new. (Leaving is the whole table's, `table-area`.)
fn entered(id: BlockId, o: Over, cx: &mut Context<Editor>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    cx.listener(move |ed, on: &bool, _, cx| {
        if *on && ed.tables.over != Some((id, o)) {
            ed.tables.over = Some((id, o));
            cx.notify();
        }
    })
}

/// A row's grip (in the gutter before it) or a column's (above it), drawn
/// if `shown`; its place is always there for the pointer. A press opens
/// its menu.
fn grip(id: BlockId, g: Grip, shown: bool, cx: &mut Context<Editor>) -> AnyElement {
    let (key, n) = match g {
        Grip::Row(r) => ("row-grip", r),
        Grip::Col(c) => ("col-grip", c),
    };
    let pill = div()
        .debug_selector(move || format!("{key}-{n}"))
        .rounded(px(2.))
        .bg(color::border())
        .group_hover(SharedString::from(format!("{key}-{}-{n}", id.0)), |s| s.bg(color::muted_foreground()));
    let pill = match g {
        Grip::Row(_) => pill.w(px(5.)).h(px(16.)),
        Grip::Col(_) => pill.w(px(16.)).h(px(5.)),
    };
    let area = div()
        .id(SharedString::from(format!("{key}-{}-{n}", id.0)))
        .debug_selector(move || format!("{key}-place-{n}"))
        .group(SharedString::from(format!("{key}-{}-{n}", id.0)))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_hover(entered(id, Over::Grip(g), cx))
        .tip(
            match g {
                Grip::Row(_) => "Row",
                Grip::Col(_) => "Column",
            },
            None,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ed, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.focus(&ed.focus, cx);
                ed.open_grip_menu(id, g, ev.position, cx);
            }),
        )
        .children(shown.then_some(pill));
    match g {
        Grip::Row(_) => area.absolute().top_0().bottom_0().left(px(-GUTTER + 2.)).w(px(GUTTER - 6.)).into_any_element(),
        Grip::Col(_) => area.size_full().into_any_element(),
    }
}

/// The + bar on the table's right (a column) or under it (`row`), drawn if
/// `shown`; its place is always there for the pointer.
fn plus_bar(id: BlockId, row: bool, shown: bool, cx: &mut Context<Editor>) -> AnyElement {
    let key = if row { "table-add-row" } else { "table-add-col" };
    let d = div()
        .id((key, id.0 as usize))
        .debug_selector(move || format!("{key}-place"))
        .absolute()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::design::shape::radius_small()))
        .cursor_pointer()
        .text_size(px(crate::design::shape::ui_small()))
        .text_color(color::muted_foreground())
        .on_hover(entered(id, Over::Plus { row }, cx))
        .hover(|s| s.bg(color::muted()))
        .tip(if row { "Add a row" } else { "Add a column" }, None)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ed, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                ed.table_add(id, row, cx);
            }),
        )
        .children(shown.then(|| div().debug_selector(move || key.into()).child("+")));
    let d = if row {
        d.left_0().right_0().bottom(px(-PLUS + 2.)).h(px(PLUS - 5.))
    } else {
        d.top_0().bottom_0().right(px(-PLUS + 2.)).w(px(PLUS - 5.))
    };
    d.into_any_element()
}

impl Editor {
    fn table_index(&self, id: BlockId) -> Option<usize> {
        self.core.doc.blocks.iter().position(|b| b.id == id)
    }

    /// The + bars: a row at the bottom or a column at the right, the caret
    /// in its first cell. One undo step.
    fn table_add(&mut self, id: BlockId, row: bool, cx: &mut Context<Self>) {
        let Some(i) = self.table_index(id) else { return };
        let Some((rows, cols)) = self.core.table_at(i).map(|t| (t.rows.len(), t.cols())) else { return };
        let done = if row { self.core.table_insert_row(i, rows) } else { self.core.table_insert_col(i, cols) };
        if done {
            if row { self.core.caret_into(i, rows, 0) } else { self.core.caret_into(i, 0, cols) }
            self.vim_mouse();
            self.reveal = Some(0);
        }
        cx.notify();
    }

    /// A grip pressed: its row or column selected (or the selected ones
    /// it's among, whole), and its menu open.
    fn open_grip_menu(&mut self, id: BlockId, g: Grip, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(i) = self.table_index(id) else { return };
        let Some((rows, cols)) = self.core.table_at(i).map(|t| (t.rows.len(), t.cols())) else { return };
        let rect = self.core.cells_rect().filter(|(ti, ..)| *ti == i);
        match g {
            Grip::Row(r) => {
                let (a, b) = match rect {
                    Some((_, rr, _)) if rr.contains(&r) => (rr.start, rr.end - 1),
                    _ => (r, r),
                };
                self.core.select_cells_to(i, (a, 0), (b, cols - 1));
            }
            Grip::Col(c) => {
                let (a, b) = match rect {
                    Some((_, _, cc)) if cc.contains(&c) => (cc.start, cc.end - 1),
                    _ => (c, c),
                };
                self.core.select_cells_to(i, (0, a), (rows - 1, b));
            }
        }
        self.tables.menu = Some(GripMenu { at, table: id, grip: g });
        self.tables.menus += 1;
        cx.notify();
    }

    /// A grip menu's item, on the selected rows or columns. One undo step.
    pub(super) fn grip_act(&mut self, act: GripAct, cx: &mut Context<Self>) {
        let Some(m) = self.tables.menu.take() else { return };
        let Some(i) = self.table_index(m.table) else { return };
        let Some((rows, cols)) = self.core.table_at(i).map(|t| (t.rows.len(), t.cols())) else { return };
        let (rr, cc) = match self.core.cells_rect().filter(|(ti, ..)| *ti == i) {
            Some((_, rr, cc)) => (rr, cc),
            None => match m.grip {
                Grip::Row(r) => (r..r + 1, 0..cols),
                Grip::Col(c) => (0..rows, c..c + 1),
            },
        };
        let c = &mut self.core;
        match (m.grip, act) {
            (Grip::Row(_), GripAct::InsertBefore) => {
                c.table_insert_row(i, rr.start);
                c.caret_into(i, rr.start, 0);
            }
            (Grip::Row(_), GripAct::InsertAfter) => {
                c.table_insert_row(i, rr.end);
                c.caret_into(i, rr.end, 0);
            }
            (Grip::Row(_), GripAct::MoveBack) => drop(c.table_move_rows(i, rr, -1)),
            (Grip::Row(_), GripAct::MoveForward) => drop(c.table_move_rows(i, rr, 1)),
            (Grip::Row(_), GripAct::Duplicate) => {
                c.table_duplicate_rows(i, rr.clone());
                c.caret_into(i, rr.end, 0);
            }
            (Grip::Row(_), GripAct::Delete) => {
                if rr.len() >= rows {
                    c.table_delete(i);
                } else {
                    c.table_delete_rows(i, rr);
                }
            }
            (Grip::Col(_), GripAct::InsertBefore) => {
                c.table_insert_col(i, cc.start);
                c.caret_into(i, 0, cc.start);
            }
            (Grip::Col(_), GripAct::InsertAfter) => {
                c.table_insert_col(i, cc.end);
                c.caret_into(i, 0, cc.end);
            }
            (Grip::Col(_), GripAct::MoveBack) => drop(c.table_move_cols(i, cc, -1)),
            (Grip::Col(_), GripAct::MoveForward) => drop(c.table_move_cols(i, cc, 1)),
            (Grip::Col(_), GripAct::Duplicate) => {
                c.table_duplicate_cols(i, cc.clone());
                c.caret_into(i, 0, cc.end);
            }
            (Grip::Col(_), GripAct::Delete) => {
                if cc.len() >= cols {
                    c.table_delete(i);
                } else {
                    c.table_delete_cols(i, cc);
                }
            }
            (Grip::Col(_), GripAct::Align(a)) => drop(c.table_align(i, cc, a)),
            (Grip::Row(_), GripAct::Align(_)) => {}
        }
        // Moved rows and columns stay selected; after anything else, the
        // caret is where it went.
        if !matches!(act, GripAct::MoveBack | GripAct::MoveForward | GripAct::Align(_)) {
            self.core.cells = None;
        }
        self.vim_mouse();
        self.reveal = Some(0);
        cx.notify();
    }

    /// The table part of the right-click menu.
    pub(super) fn table_act(&mut self, id: BlockId, act: TableAct, cx: &mut Context<Self>) {
        let Some(i) = self.table_index(id) else { return };
        let Some(t) = self.core.table_at(i).cloned() else { return };
        match act {
            TableAct::ToggleHeader => drop(self.core.table_toggle_header(i)),
            TableAct::Distribute => {
                let w = self.table_widths(id, &t, false, cx);
                self.core.table_distribute(i, &w);
            }
            TableAct::CopyMarkdown => {
                let b = learning_skills_core::Block::new(BlockId(1), learning_skills_core::BlockKind::Table(t));
                let doc = learning_skills_core::Document { blocks: vec![b], ..Default::default() };
                let md = learning_skills_core::format::markdown::to_markdown(&doc).trim_end().to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(md));
            }
            TableAct::Delete => {
                self.core.table_delete(i);
                self.vim_mouse();
            }
        }
        cx.notify();
    }

    /// A grip's menu, while it's open.
    pub(super) fn grip_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.tables.menu?;
        let i = self.table_index(m.table)?;
        let t = self.core.table_at(i)?;
        let (rows, cols) = (t.rows.len(), t.cols());
        let (rr, cc) = match self.core.cells_rect().filter(|(ti, ..)| *ti == i) {
            Some((_, rr, cc)) => (rr, cc),
            None => (0..1, 0..1),
        };
        let item = |key: &'static str, label: String, act: GripAct, off: bool, cx: &mut Context<Self>| {
            MenuItem::new(key, label).disabled(off).destructive(act == GripAct::Delete).on_click(cx.listener(move |ed, _, _, cx| ed.grip_act(act, cx)))
        };
        let mut pop = Popover::new(("table-grip-menu", self.tables.menus))
            .on_dismiss(cx.listener(|ed, _: &(), _, cx| {
                if ed.tables.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match m.grip {
            Grip::Row(_) => {
                let many = rr.len() > 1;
                let s = if many { "Rows" } else { "Row" };
                pop = pop
                    .child(item("grip-before", "Insert Row Above".into(), GripAct::InsertBefore, false, cx))
                    .child(item("grip-after", "Insert Row Below".into(), GripAct::InsertAfter, false, cx))
                    .child(MenuSeparator::new())
                    .child(item("grip-back", format!("Move {s} Up"), GripAct::MoveBack, rr.start == 0, cx))
                    .child(item("grip-fwd", format!("Move {s} Down"), GripAct::MoveForward, rr.end >= rows, cx))
                    .child(item("grip-dup", format!("Duplicate {s}"), GripAct::Duplicate, false, cx))
                    .child(MenuSeparator::new())
                    .child(item("grip-del", if rr.len() >= rows { "Delete Table".into() } else { format!("Delete {s}") }, GripAct::Delete, false, cx));
            }
            Grip::Col(_) => {
                let many = cc.len() > 1;
                let s = if many { "Columns" } else { "Column" };
                let align = t.col_aligns.get(cc.start).copied().unwrap_or(Align::Left);
                pop = pop
                    .child(item("grip-before", "Insert Column Left".into(), GripAct::InsertBefore, false, cx))
                    .child(item("grip-after", "Insert Column Right".into(), GripAct::InsertAfter, false, cx))
                    .child(MenuSeparator::new())
                    .child(item("grip-back", format!("Move {s} Left"), GripAct::MoveBack, cc.start == 0, cx))
                    .child(item("grip-fwd", format!("Move {s} Right"), GripAct::MoveForward, cc.end >= cols, cx))
                    .child(item("grip-dup", format!("Duplicate {s}"), GripAct::Duplicate, false, cx))
                    .child(MenuSeparator::new())
                    .child(item("grip-left", "Align Left".into(), GripAct::Align(Align::Left), false, cx).checked(align == Align::Left && !many))
                    .child(item("grip-centre", "Align Centre".into(), GripAct::Align(Align::Center), false, cx).checked(align == Align::Center && !many))
                    .child(item("grip-right", "Align Right".into(), GripAct::Align(Align::Right), false, cx).checked(align == Align::Right && !many))
                    .child(MenuSeparator::new())
                    .child(item("grip-del", if cc.len() >= cols { "Delete Table".into() } else { format!("Delete {s}") }, GripAct::Delete, false, cx));
            }
        }
        Some(deferred(anchored().position(m.at).snap_to_window_with_margin(px(EDGE)).child(pop)).with_priority(1).into_any_element())
    }
}
