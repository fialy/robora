//! Table cells as places to type. Each cell has an id of its own while
//! the note is open (`TableCell::id`, from the same counter as blocks), so
//! `Pos { block: cell_id, offset }` is a caret in it and the text
//! operations work on its text as on a paragraph's: typing, deleting,
//! marks, links, the input method, undo. What a cell doesn't do: split or
//! merge (Enter goes to the cell below, ⇧Enter is a line break, Backspace
//! at its start does nothing), turn into another kind, or take Markdown
//! shortcuts.
//!
//! Also here: moving between cells and out of the table, a rectangle of
//! cells selected (`CellSel`), and the table's structural edits (rows,
//! columns, widths, header), each one undo step.
//!
//! Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT (the cell
//! selection and the row/column operations, fitted to cells holding
//! text rather than blocks).

use super::{Core, EditKind, Pos, Sel};
use crate::{Align, Block, BlockId, BlockKind, Marks, RichText, Table, TableCell};
use std::ops::Range;

/// Where a cell is: its table's index in `doc.blocks`, its row and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellAt {
    pub table: usize,
    pub row: usize,
    pub col: usize,
}

/// Cells selected as a rectangle (dragged across, ⇧-arrows past a cell's
/// edge, ⌘A twice): from `anchor` to `head`, (row, column).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSel {
    /// The table's block id.
    pub table: BlockId,
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

impl CellSel {
    /// Rows and columns covered, clamped to a table of `rows` × `cols`.
    pub fn rect(&self, rows: usize, cols: usize) -> (Range<usize>, Range<usize>) {
        let (rows, cols) = (rows.max(1), cols.max(1));
        let r = (self.anchor.0.min(self.head.0).min(rows - 1), self.anchor.0.max(self.head.0).min(rows - 1));
        let c = (self.anchor.1.min(self.head.1).min(cols - 1), self.anchor.1.max(self.head.1).min(cols - 1));
        (r.0..r.1 + 1, c.0..c.1 + 1)
    }

    pub fn contains(&self, rows: usize, cols: usize, r: usize, c: usize) -> bool {
        let (rr, cc) = self.rect(rows, cols);
        rr.contains(&r) && cc.contains(&c)
    }
}

/// A new table's width for a column without one (points).
pub const DEFAULT_WIDTH: f32 = 120.;
pub const MIN_WIDTH: f32 = 80.;
pub const MAX_WIDTH: f32 = 360.;

impl Core {
    // ---- finding cells ----

    /// The cell with id `id`.
    pub fn cell_at(&self, id: BlockId) -> Option<CellAt> {
        if id.0 == 0 {
            return None;
        }
        for (i, b) in self.doc.blocks.iter().enumerate() {
            if let BlockKind::Table(t) = &b.kind {
                for (r, row) in t.rows.iter().enumerate() {
                    if let Some(c) = row.iter().position(|c| c.id == id) {
                        return Some(CellAt { table: i, row: r, col: c });
                    }
                }
            }
        }
        None
    }

    /// The caret's cell, if it's in one.
    pub fn caret_cell(&self) -> Option<CellAt> {
        self.cell_at(self.sel?.caret.block)
    }

    pub fn table_at(&self, i: usize) -> Option<&Table> {
        match &self.doc.blocks.get(i)?.kind {
            BlockKind::Table(t) => Some(t),
            _ => None,
        }
    }

    fn table_at_mut(&mut self, i: usize) -> Option<&mut Table> {
        match &mut self.doc.blocks.get_mut(i)?.kind {
            BlockKind::Table(t) => Some(t),
            _ => None,
        }
    }

    /// The id of cell (`row`, `col`) of the table at `i`.
    pub fn cell_id(&self, i: usize, row: usize, col: usize) -> Option<BlockId> {
        Some(self.table_at(i)?.rows.get(row)?.get(col)?.id)
    }

    /// A block's text, or a cell's.
    pub fn text_of(&self, id: BlockId) -> Option<&RichText> {
        if let Some(i) = self.block_index(id) {
            return Some(&self.doc.blocks[i].text);
        }
        let at = self.cell_at(id)?;
        Some(&self.table_at(at.table)?.rows[at.row][at.col].text)
    }

    pub(crate) fn text_mut(&mut self, id: BlockId) -> Option<&mut RichText> {
        if let Some(i) = self.block_index(id) {
            return Some(&mut self.doc.blocks[i].text);
        }
        let at = self.cell_at(id)?;
        Some(&mut self.table_at_mut(at.table)?.rows[at.row][at.col].text)
    }

    /// Every cell gets an id (a new table's cells, a pasted one's, a copy's
    /// that has its original's): unique among blocks and cells.
    pub fn ensure_cell_ids(&mut self) {
        let mut seen: std::collections::HashSet<BlockId> = std::collections::HashSet::new();
        fn blocks(b: &[Block], seen: &mut std::collections::HashSet<BlockId>) {
            for b in b {
                seen.insert(b.id);
                blocks(&b.children, seen);
            }
        }
        blocks(&self.doc.blocks, &mut seen);
        let mut need: Vec<(usize, usize, usize)> = Vec::new();
        for (i, b) in self.doc.blocks.iter().enumerate() {
            if let BlockKind::Table(t) = &b.kind {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if cell.id.0 == 0 || !seen.insert(cell.id) {
                            need.push((i, r, c));
                        }
                    }
                }
            }
        }
        for (i, r, c) in need {
            let id = self.fresh_id();
            if let Some(t) = self.table_at_mut(i) {
                t.rows[r][c].id = id;
            }
        }
    }

    /// Document order of a place: block, then cell (row by row), then
    /// offset.
    pub(crate) fn order_key(&self, p: Pos) -> Option<(usize, usize, usize)> {
        if let Some(i) = self.block_index(p.block) {
            return Some((i, 0, p.offset));
        }
        let at = self.cell_at(p.block)?;
        let cols = self.table_at(at.table)?.cols();
        Some((at.table, 1 + at.row * cols + at.col, p.offset))
    }

    /// The selection within one cell: its id and range (clamped). `None`
    /// when the selection isn't in a cell, or spans cells.
    pub(crate) fn cell_range(&self) -> Option<(BlockId, Range<usize>)> {
        let sel = self.sel?;
        if sel.anchor.block != sel.caret.block {
            return None;
        }
        let id = sel.caret.block;
        self.cell_at(id)?;
        let t = &self.text_of(id)?.text;
        let fit = |o: usize| super::sel::clamp_boundary(t, o.min(t.len()));
        let (a, b) = (fit(sel.anchor.offset), fit(sel.caret.offset));
        Some((id, a.min(b)..a.max(b)))
    }

    // ---- typing in a cell ----

    /// `insert` in a cell: the selection (in the cell) replaced, typing
    /// coalesced as in a paragraph, no Markdown shortcuts. `false` when
    /// the caret isn't in a cell.
    pub(crate) fn cell_insert(&mut self, text: &str) -> bool {
        if self.cells.is_some() {
            return self.cells_type(text);
        }
        let Some((id, r)) = self.cell_range() else { return false };
        if !r.is_empty() || !self.coalescing(EditKind::Insert, id) {
            self.reset_coalesce();
            self.checkpoint();
        }
        self.cell_put(id, r, text);
        self.mark_edit(EditKind::Insert, id);
        true
    }

    /// Replace `range` of cell `id` with `text` (marks from before it, or
    /// pending); the caret after it. No checkpoint.
    pub(crate) fn cell_put(&mut self, id: BlockId, range: Range<usize>, text: &str) {
        let pending = self.pending_marks.take();
        let Some(rt) = self.text_mut(id) else { return };
        let end = rt.text.floor_char_boundary(range.end.min(rt.text.len()));
        let start = rt.text.floor_char_boundary(range.start.min(end));
        let marks = pending.clone().unwrap_or_else(|| rt.marks_at(start));
        let mut ins = RichText::default();
        ins.push(text, marks);
        rt.replace(start..end, &ins);
        // A caret mark (⌘B before typing) lasts while typing goes on.
        self.pending_marks = pending.filter(|m| m.code || m.bold || m.italic || m.underline || m.strike);
        self.sel = Some(Sel::caret(Pos { block: id, offset: start + text.len() }));
        self.touch();
    }

    /// ⌫ in a cell: the selection, or the character before the caret;
    /// nothing at the cell's start.
    pub(crate) fn cell_backspace(&mut self) -> bool {
        if self.cells.is_some() {
            self.cells_clear();
            return true;
        }
        let Some((id, r)) = self.cell_range() else { return false };
        self.pending_marks = None;
        if !r.is_empty() {
            self.reset_coalesce();
            self.checkpoint();
            self.cell_put(id, r, "");
            return true;
        }
        if r.start == 0 {
            return true;
        }
        if !self.coalescing(EditKind::Backspace, id) {
            self.checkpoint();
        }
        let from = super::sel::step_back(&self.text_of(id).map(|t| t.text.clone()).unwrap_or_default(), r.start);
        if let Some(rt) = self.text_mut(id) {
            rt.delete(from..r.start);
        }
        self.sel = Some(Sel::caret(Pos { block: id, offset: from }));
        self.mark_edit(EditKind::Backspace, id);
        true
    }

    /// ⌦ in a cell: the selection, or the character after the caret;
    /// nothing at its end.
    pub(crate) fn cell_delete_forward(&mut self) -> bool {
        if self.cells.is_some() {
            self.cells_clear();
            return true;
        }
        let Some((id, r)) = self.cell_range() else { return false };
        self.pending_marks = None;
        if !r.is_empty() {
            self.reset_coalesce();
            self.checkpoint();
            self.cell_put(id, r, "");
            return true;
        }
        let text = self.text_of(id).map(|t| t.text.clone()).unwrap_or_default();
        if r.start >= text.len() {
            return true;
        }
        if !self.coalescing(EditKind::DeleteForward, id) {
            self.checkpoint();
        }
        let to = super::sel::step_forward(&text, r.start);
        if let Some(rt) = self.text_mut(id) {
            rt.delete(r.start..to);
        }
        self.mark_edit(EditKind::DeleteForward, id);
        true
    }

    /// ⇧Enter in a cell: a line break (`<br>` in Markdown).
    pub(crate) fn cell_line_break(&mut self) -> bool {
        let Some((id, r)) = self.cell_range() else { return false };
        self.reset_coalesce();
        self.checkpoint();
        self.cell_put(id, r, "\n");
        self.reset_coalesce();
        true
    }

    /// Enter in a cell: to the cell below, a new row when it's the last.
    pub(crate) fn cell_enter(&mut self) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        self.pending_marks = None;
        self.reset_coalesce();
        let rows = self.table_at(at.table).map_or(0, |t| t.rows.len());
        if at.row + 1 >= rows {
            self.table_insert_row(at.table, rows);
        }
        if let Some(id) = self.cell_id(at.table, at.row + 1, at.col) {
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
        true
    }

    /// Tab / ⇧Tab in a cell: the next or previous cell, its text selected
    /// (as in a spreadsheet); Tab in the last cell adds a row. ⇧Tab in the
    /// first stays.
    pub fn cell_tab(&mut self, back: bool) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        self.cells = None;
        self.pending_marks = None;
        self.reset_coalesce();
        let Some(t) = self.table_at(at.table) else { return true };
        let (rows, cols) = (t.rows.len(), t.cols().max(1));
        let n = at.row * cols + at.col;
        let next = if back {
            match n.checked_sub(1) {
                Some(n) => n,
                None => return true,
            }
        } else {
            n + 1
        };
        if next >= rows * cols {
            self.table_insert_row(at.table, rows);
        }
        let (r, c) = (next / cols, next % cols);
        if let Some(id) = self.cell_id(at.table, r, c) {
            let len = self.text_of(id).map_or(0, |t| t.len());
            self.sel = Some(Sel { anchor: Pos { block: id, offset: 0 }, caret: Pos { block: id, offset: len } });
        }
        true
    }

    // ---- moving between cells ----

    /// The place before `p` when it's at a cell's start: the end of the
    /// cell before (row by row), or of the block before the table.
    pub(crate) fn cell_step_left(&self, at: CellAt) -> Option<Pos> {
        let t = self.table_at(at.table)?;
        let cols = t.cols().max(1);
        let n = at.row * cols + at.col;
        if n > 0 {
            let id = self.cell_id(at.table, (n - 1) / cols, (n - 1) % cols)?;
            return Some(Pos { block: id, offset: self.text_of(id)?.len() });
        }
        self.end_of_block(at.table.checked_sub(1)?)
    }

    /// The place after a cell's end: the next cell's start, or the block
    /// after the table's.
    pub(crate) fn cell_step_right(&self, at: CellAt) -> Option<Pos> {
        let t = self.table_at(at.table)?;
        let cols = t.cols().max(1);
        let n = at.row * cols + at.col + 1;
        if n < t.rows.len() * cols {
            return Some(Pos { block: self.cell_id(at.table, n / cols, n % cols)?, offset: 0 });
        }
        self.start_of_block(at.table + 1)
    }

    /// ↑ / ↓ out of a cell's first or last line: the same column in the
    /// row above or below, else the block before or after the table.
    pub(crate) fn cell_step_vertical(&self, at: CellAt, offset: usize, down: bool) -> Option<Pos> {
        let t = self.table_at(at.table)?;
        let row = if down { Some(at.row + 1).filter(|r| *r < t.rows.len()) } else { at.row.checked_sub(1) };
        if let Some(r) = row {
            let id = self.cell_id(at.table, r, at.col)?;
            let text = &self.text_of(id)?.text;
            return Some(Pos { block: id, offset: super::sel::clamp_boundary(text, offset.min(text.len())) });
        }
        if down { self.start_of_block(at.table + 1) } else { self.end_of_block(at.table.checked_sub(1)?) }
    }

    /// The start of block `i`: a table's first cell.
    pub(crate) fn start_of_block(&self, i: usize) -> Option<Pos> {
        let b = self.doc.blocks.get(i)?;
        if let BlockKind::Table(t) = &b.kind
            && let Some(c) = t.rows.first().and_then(|r| r.first())
        {
            return Some(Pos { block: c.id, offset: 0 });
        }
        Some(Pos { block: b.id, offset: 0 })
    }

    /// The end of block `i`: a table's last cell's.
    pub(crate) fn end_of_block(&self, i: usize) -> Option<Pos> {
        let b = self.doc.blocks.get(i)?;
        if let BlockKind::Table(t) = &b.kind
            && let Some(c) = t.rows.last().and_then(|r| r.last())
        {
            return Some(Pos { block: c.id, offset: c.text.len() });
        }
        Some(Pos { block: b.id, offset: b.text.len() })
    }

    /// ↓ in the last row of a table that ends the note: a paragraph after
    /// it to go to (one undo step).
    pub fn cell_down_out(&mut self) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        let Some(t) = self.table_at(at.table) else { return false };
        if at.row + 1 < t.rows.len() || at.table + 1 < self.doc.blocks.len() {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        let id = self.fresh_id();
        let mut b = Block::new(id, BlockKind::Text);
        b.depth = self.doc.blocks[at.table].depth;
        self.doc.blocks.insert(at.table + 1, b);
        self.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
        true
    }

    // ---- selecting cells ----

    /// A selection from outside a table that would end in one (`to`, from
    /// `from`): it covers the table whole, ending on its other side (where
    /// it was, if there's nothing there).
    pub fn past_table(&self, from: Pos, to: Pos) -> Pos {
        let Some(at) = self.cell_at(to.block) else { return to };
        if self.cell_at(from.block).is_some_and(|f| f.table == at.table) {
            return to;
        }
        let forward = self.pos_cmp(to, from).is_gt();
        let past = if forward { self.start_of_block(at.table + 1) } else { at.table.checked_sub(1).and_then(|i| self.end_of_block(i)) };
        past.filter(|p| self.cell_at(p.block).is_none()).unwrap_or(from)
    }

    /// ⌘A in a cell: its text; then the whole table.
    pub(crate) fn cell_select_all(&mut self) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        let Some((id, r)) = self.cell_range() else { return false };
        let len = self.text_of(id).map_or(0, |t| t.len());
        let Some(t) = self.table_at(at.table) else { return false };
        if self.cells.is_some() || (r.start == 0 && r.end == len) {
            let (rows, cols) = (t.rows.len(), t.cols());
            self.cells = Some(CellSel { table: self.doc.blocks[at.table].id, anchor: (0, 0), head: (rows.saturating_sub(1), cols.saturating_sub(1)) });
        } else {
            self.sel = Some(Sel { anchor: Pos { block: id, offset: 0 }, caret: Pos { block: id, offset: len } });
        }
        true
    }

    /// The selected cells' table (its index) and rectangle.
    pub fn cells_rect(&self) -> Option<(usize, Range<usize>, Range<usize>)> {
        let s = self.cells?;
        let i = self.block_index(s.table)?;
        let t = self.table_at(i)?;
        let (r, c) = s.rect(t.rows.len(), t.cols());
        Some((i, r, c))
    }

    /// Select cells from the caret's (or the selection's anchor) cell to
    /// `to` (row, col): a drag across cells, ⇧-arrows past an edge.
    pub fn select_cells_to(&mut self, table: usize, from: (usize, usize), to: (usize, usize)) {
        let Some(b) = self.doc.blocks.get(table) else { return };
        self.cells = Some(CellSel { table: b.id, anchor: from, head: to });
        if let Some(id) = self.cell_id(table, to.0, to.1) {
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
        self.pending_marks = None;
        self.reset_coalesce();
    }

    /// ⇧-arrow from a caret at its cell's edge: the rectangle grows a
    /// cell that way (`dr`, `dc`). `false` if it isn't at the edge.
    pub fn extend_cells(&mut self, dr: isize, dc: isize) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        let Some(t) = self.table_at(at.table) else { return false };
        let (rows, cols) = (t.rows.len() as isize, t.cols() as isize);
        let (anchor, head) = match self.cells {
            Some(s) => (s.anchor, s.head),
            None => ((at.row, at.col), (at.row, at.col)),
        };
        let r = (head.0 as isize + dr).clamp(0, rows - 1) as usize;
        let c = (head.1 as isize + dc).clamp(0, cols - 1) as usize;
        self.select_cells_to(at.table, anchor, (r, c));
        true
    }

    /// The selected cells' text: rows of tab-separated cells (TSV).
    pub fn cells_tsv(&self) -> Option<String> {
        let (i, rr, cc) = self.cells_rect()?;
        let t = self.table_at(i)?;
        let lines: Vec<String> = rr
            .map(|r| cc.clone().map(|c| tsv_field(&t.rows[r][c].text.text)).collect::<Vec<_>>().join("\t"))
            .collect();
        Some(lines.join("\n"))
    }

    /// The selected cells as a Markdown table (the first selected row its
    /// header).
    pub fn cells_markdown(&self) -> Option<String> {
        let b = self.cells_block()?;
        Some(crate::format::markdown::to_markdown(&crate::Document { blocks: vec![b], ..Default::default() }).trim_end().to_string())
    }

    /// The selected cells as a table block (the first selected row its
    /// header): what [`Self::cells_markdown`] writes.
    pub fn cells_block(&self) -> Option<Block> {
        let (i, rr, cc) = self.cells_rect()?;
        let t = self.table_at(i)?;
        let sub = Table {
            col_aligns: cc.clone().map(|c| t.col_aligns.get(c).copied().unwrap_or_default()).collect(),
            rows: rr.map(|r| cc.clone().map(|c| t.rows[r][c].clone()).collect()).collect(),
            ..Table::default()
        };
        let mut b = Block::new(BlockId(1), BlockKind::Table(sub));
        b.text = RichText::default();
        Some(b)
    }

    /// Delete / Backspace on selected cells: their text goes (one step).
    pub fn cells_clear(&mut self) {
        let Some((i, rr, cc)) = self.cells_rect() else { return };
        self.reset_coalesce();
        self.checkpoint();
        if let Some(t) = self.table_at_mut(i) {
            for r in rr {
                for c in cc.clone() {
                    t.rows[r][c].text = RichText::default();
                }
            }
        }
        if let Some(s) = self.sel {
            self.sel = Some(Sel::caret(Pos { block: s.caret.block, offset: 0 }));
        }
    }

    /// Typing on selected cells: the first one's text is replaced, the
    /// caret in it, the rest kept.
    fn cells_type(&mut self, text: &str) -> bool {
        let Some((i, rr, cc)) = self.cells_rect() else { return false };
        self.cells = None;
        self.reset_coalesce();
        self.checkpoint();
        let Some(id) = self.cell_id(i, rr.start, cc.start) else { return true };
        if let Some(rt) = self.text_mut(id) {
            *rt = RichText::plain(text);
        }
        self.sel = Some(Sel::caret(Pos { block: id, offset: text.len() }));
        self.mark_edit(EditKind::Insert, id);
        true
    }

    // ---- marks in a cell ----

    /// `toggle_mark` on a selection in a cell (on selected cells: all of
    /// their text).
    pub(crate) fn cell_toggle_mark(&mut self, get: fn(&Marks) -> bool, set: fn(&mut Marks, bool)) -> bool {
        if let Some((i, rr, cc)) = self.cells_rect() {
            let Some(t) = self.table_at(i) else { return true };
            let mut cells = Vec::new();
            for r in rr {
                for c in cc.clone() {
                    if !t.rows[r][c].text.is_empty() {
                        cells.push((r, c));
                    }
                }
            }
            if cells.is_empty() {
                return true;
            }
            let all = cells.iter().all(|&(r, c)| {
                let rt = &t.rows[r][c].text;
                rt.all_marks(0..rt.len(), get)
            });
            self.reset_coalesce();
            self.checkpoint();
            if let Some(t) = self.table_at_mut(i) {
                for (r, c) in cells {
                    let rt = &mut t.rows[r][c].text;
                    let len = rt.len();
                    rt.update_marks(0..len, |m| set(m, !all));
                }
            }
            return true;
        }
        let Some((id, r)) = self.cell_range() else { return false };
        if r.is_empty() {
            return false;
        }
        let Some(rt) = self.text_of(id) else { return true };
        let all = rt.all_marks(r.clone(), get);
        self.reset_coalesce();
        self.checkpoint();
        if let Some(rt) = self.text_mut(id) {
            rt.update_marks(r, |m| set(m, !all));
        }
        true
    }

    // ---- structure: rows and columns ----

    /// A change to the table at `i` as one undo step, new cells given ids,
    /// the selection kept in the table. `false` (nothing done) when it
    /// isn't a table or `f` changed nothing.
    pub(crate) fn edit_table(&mut self, i: usize, f: impl FnOnce(&mut Table)) -> bool {
        let Some(t) = self.table_at(i) else { return false };
        let mut new = t.clone();
        f(&mut new);
        new.square_up();
        if new.rows.is_empty() || new.cols() == 0 {
            return false;
        }
        if self.table_at(i).is_some_and(|t| *t == new && t.widths == new.widths && t.header == new.header && same_ids(t, &new)) {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        if let Some(t) = self.table_at_mut(i) {
            *t = new;
        }
        self.ensure_cell_ids();
        true
    }

    /// A row of empty cells at `at` (0 ..= rows).
    pub fn table_insert_row(&mut self, i: usize, at: usize) -> bool {
        self.edit_table(i, |t| {
            let at = at.min(t.rows.len());
            t.rows.insert(at, vec![TableCell::default(); t.cols()]);
        })
    }

    /// A column of empty cells at `at` (0 ..= cols).
    pub fn table_insert_col(&mut self, i: usize, at: usize) -> bool {
        self.edit_table(i, |t| {
            let at = at.min(t.cols());
            t.col_aligns.insert(at, Align::Left);
            for r in &mut t.rows {
                r.insert(at.min(r.len()), TableCell::default());
            }
            if let Some(w) = &mut t.widths {
                w.insert(at.min(w.len()), DEFAULT_WIDTH);
            }
        })
    }

    /// Rows `rows` go (not the last one: the table goes instead, with
    /// `table_delete`). The caret to the row that takes their place.
    pub fn table_delete_rows(&mut self, i: usize, rows: Range<usize>) -> bool {
        let (col, n) = (self.caret_cell().map_or(0, |a| a.col), self.table_at(i).map_or(0, |t| t.rows.len()));
        if rows.start >= n || rows.len() >= n {
            return false;
        }
        let done = self.edit_table(i, |t| {
            t.rows.drain(rows.start..rows.end.min(t.rows.len()));
        });
        if done {
            let r = rows.start.min(self.table_at(i).map_or(1, |t| t.rows.len()) - 1);
            self.caret_into(i, r, col);
        }
        done
    }

    /// Columns `cols` go (not the last one).
    pub fn table_delete_cols(&mut self, i: usize, cols: Range<usize>) -> bool {
        let (row, n) = (self.caret_cell().map_or(0, |a| a.row), self.table_at(i).map_or(0, |t| t.cols()));
        if cols.start >= n || cols.len() >= n {
            return false;
        }
        let done = self.edit_table(i, |t| {
            let end = cols.end.min(t.cols());
            t.col_aligns.drain(cols.start..end);
            for r in &mut t.rows {
                r.drain(cols.start..end.min(r.len()));
            }
            if let Some(w) = &mut t.widths {
                w.drain(cols.start..end.min(w.len()));
            }
        });
        if done {
            let c = cols.start.min(self.table_at(i).map_or(1, |t| t.cols()) - 1);
            self.caret_into(i, row, c);
        }
        done
    }

    /// Rows `rows` moved one up (`by` -1) or down (+1); the selection
    /// moves with them.
    pub fn table_move_rows(&mut self, i: usize, rows: Range<usize>, by: isize) -> bool {
        let n = self.table_at(i).map_or(0, |t| t.rows.len());
        if rows.is_empty() || (by < 0 && rows.start == 0) || (by > 0 && rows.end >= n) {
            return false;
        }
        let done = self.edit_table(i, |t| {
            if by < 0 {
                t.rows[rows.start - 1..rows.end].rotate_left(1);
            } else {
                t.rows[rows.start..rows.end + 1].rotate_right(1);
            }
        });
        if done && let Some(s) = self.cells.as_mut() {
            let m = |r: usize| (r as isize + by) as usize;
            s.anchor.0 = m(s.anchor.0);
            s.head.0 = m(s.head.0);
        }
        done
    }

    /// Columns `cols` moved one left (-1) or right (+1).
    pub fn table_move_cols(&mut self, i: usize, cols: Range<usize>, by: isize) -> bool {
        let n = self.table_at(i).map_or(0, |t| t.cols());
        if cols.is_empty() || (by < 0 && cols.start == 0) || (by > 0 && cols.end >= n) {
            return false;
        }
        let span = if by < 0 { cols.start - 1..cols.end } else { cols.start..cols.end + 1 };
        fn rot<T>(v: &mut [T], left: bool) {
            if left { v.rotate_left(1) } else { v.rotate_right(1) }
        }
        let left = by < 0;
        let done = self.edit_table(i, |t| {
            rot(&mut t.col_aligns[span.clone()], left);
            for r in &mut t.rows {
                rot(&mut r[span.clone()], left);
            }
            if let Some(w) = &mut t.widths {
                let end = span.end.min(w.len());
                rot(&mut w[span.start.min(end)..end], left);
            }
        });
        if done && let Some(s) = self.cells.as_mut() {
            let m = |c: usize| (c as isize + by) as usize;
            s.anchor.1 = m(s.anchor.1);
            s.head.1 = m(s.head.1);
        }
        done
    }

    /// Rows `rows` copied, the copies after them.
    pub fn table_duplicate_rows(&mut self, i: usize, rows: Range<usize>) -> bool {
        self.edit_table(i, |t| {
            let end = rows.end.min(t.rows.len());
            let copy: Vec<Vec<TableCell>> = t.rows[rows.start.min(end)..end].iter().map(|r| r.iter().map(|c| TableCell::new(c.text.clone())).collect()).collect();
            for (k, r) in copy.into_iter().enumerate() {
                t.rows.insert(end + k, r);
            }
        })
    }

    /// Columns `cols` copied, the copies after them.
    pub fn table_duplicate_cols(&mut self, i: usize, cols: Range<usize>) -> bool {
        self.edit_table(i, |t| {
            let end = cols.end.min(t.cols());
            let start = cols.start.min(end);
            let aligns: Vec<Align> = t.col_aligns[start..end].to_vec();
            for (k, a) in aligns.into_iter().enumerate() {
                t.col_aligns.insert(end + k, a);
            }
            for r in &mut t.rows {
                let copy: Vec<TableCell> = r[start..end.min(r.len())].iter().map(|c| TableCell::new(c.text.clone())).collect();
                for (k, c) in copy.into_iter().enumerate() {
                    r.insert(end + k, c);
                }
            }
            if let Some(w) = &mut t.widths {
                let copy: Vec<f32> = w[start..end.min(w.len())].to_vec();
                for (k, x) in copy.into_iter().enumerate() {
                    w.insert(end + k, x);
                }
            }
        })
    }

    /// Columns `cols` aligned.
    pub fn table_align(&mut self, i: usize, cols: Range<usize>, a: Align) -> bool {
        self.edit_table(i, |t| {
            for c in cols {
                if let Some(x) = t.col_aligns.get_mut(c) {
                    *x = a;
                }
            }
        })
    }

    /// Column `col`'s width (clamped); the other columns keep theirs (as
    /// they're drawn now: `current`).
    pub fn table_set_width(&mut self, i: usize, col: usize, w: f32, current: &[f32]) -> bool {
        self.edit_table(i, |t| {
            let mut ws: Vec<f32> = t.widths.clone().unwrap_or_else(|| current.to_vec());
            ws.resize(t.cols(), DEFAULT_WIDTH);
            if let Some(x) = ws.get_mut(col) {
                *x = w.clamp(MIN_WIDTH, MAX_WIDTH * 2.);
            }
            t.widths = Some(ws);
        })
    }

    /// Every column as wide as the others (the table's width kept).
    pub fn table_distribute(&mut self, i: usize, current: &[f32]) -> bool {
        self.edit_table(i, |t| {
            let n = t.cols().max(1);
            let total: f32 = if current.len() == n { current.iter().sum() } else { DEFAULT_WIDTH * n as f32 };
            t.widths = Some(vec![(total / n as f32).max(MIN_WIDTH); n]);
        })
    }

    pub fn table_toggle_header(&mut self, i: usize) -> bool {
        self.edit_table(i, |t| t.header = !t.header)
    }

    /// The table goes; the caret to the block after it (or before).
    pub fn table_delete(&mut self, i: usize) -> bool {
        if self.table_at(i).is_none() {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        self.cells = None;
        self.doc.blocks.remove(i);
        if self.doc.blocks.is_empty() {
            let id = self.fresh_id();
            self.doc.blocks.push(Block::new(id, BlockKind::Text));
        }
        let p = self.start_of_block(i).or_else(|| self.end_of_block(i.saturating_sub(1)));
        self.sel = p.map(Sel::caret);
        true
    }

    /// The caret at the start of cell (`row`, `col`), clamped.
    pub fn caret_into(&mut self, i: usize, row: usize, col: usize) {
        let Some(t) = self.table_at(i) else { return };
        let r = row.min(t.rows.len().saturating_sub(1));
        let c = col.min(t.cols().saturating_sub(1));
        if let Some(id) = self.cell_id(i, r, c) {
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
    }

    /// A new table of `rows` × `cols` after the caret's block (in place of
    /// an empty paragraph), the caret in its first cell. One undo step.
    pub fn insert_table(&mut self, rows: usize, cols: usize) {
        let at = self.sel.and_then(|s| self.block_index(s.caret.block));
        self.reset_coalesce();
        self.checkpoint();
        let id = self.fresh_id();
        let b = Block::new(id, BlockKind::Table(Table::empty(rows.max(1), cols.max(1))));
        let i = match at {
            Some(i) if self.doc.blocks[i].text.is_empty() && matches!(self.doc.blocks[i].kind, BlockKind::Text) => {
                self.doc.blocks[i] = b;
                i
            }
            Some(i) => {
                self.doc.blocks.insert(i + 1, b);
                i + 1
            }
            None => {
                self.doc.blocks.push(b);
                self.doc.blocks.len() - 1
            }
        };
        // Something to type after the table.
        if i + 1 >= self.doc.blocks.len() {
            let p = self.fresh_id();
            self.doc.blocks.push(Block::new(p, BlockKind::Text));
        }
        self.ensure_cell_ids();
        self.caret_into(i, 0, 0);
    }

    /// `| a | b |` + Enter in an empty-ish paragraph: a table with that
    /// header row and one empty row, the caret in its first cell. `false`
    /// when the caret's paragraph isn't such a line.
    pub(crate) fn pipe_row_to_table(&mut self) -> bool {
        let Some(sel) = self.sel.filter(|s| s.is_collapsed()) else { return false };
        let Some(i) = self.block_index(sel.caret.block) else { return false };
        let b = &self.doc.blocks[i];
        if !matches!(b.kind, BlockKind::Text) || sel.caret.offset != b.text.len() {
            return false;
        }
        let t = b.text.text.trim();
        if !(t.starts_with('|') && t.ends_with('|') && t.len() >= 3) || t.contains('\n') {
            return false;
        }
        let cells: Vec<String> = t[1..t.len() - 1].split('|').map(|c| c.trim().to_string()).collect();
        if cells.is_empty() || cells.iter().all(|c| c.is_empty()) {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        let mut table = Table::empty(2, cells.len());
        for (c, s) in cells.into_iter().enumerate() {
            table.rows[0][c].text = RichText::plain(s);
        }
        self.doc.blocks[i].kind = BlockKind::Table(table);
        self.doc.blocks[i].text = RichText::default();
        if i + 1 >= self.doc.blocks.len() {
            let p = self.fresh_id();
            self.doc.blocks.push(Block::new(p, BlockKind::Text));
        }
        self.ensure_cell_ids();
        self.caret_into(i, 1, 0);
        true
    }

    /// Pasted text that's TSV or CSV (rows of tabs or commas) into a
    /// cell: from that cell on, one value a cell, rows and columns added
    /// as needed. One undo step. `false` when it isn't a grid.
    pub(crate) fn paste_grid(&mut self, text: &str) -> bool {
        let Some(at) = self.caret_cell() else { return false };
        let Some(grid) = parse_grid(text) else { return false };
        let (r0, c0) = match self.cells_rect() {
            Some((_, rr, cc)) => (rr.start, cc.start),
            None => (at.row, at.col),
        };
        let done = self.edit_table(at.table, |t| {
            let need_rows = r0 + grid.len();
            let need_cols = c0 + grid.iter().map(Vec::len).max().unwrap_or(0);
            while t.rows.len() < need_rows {
                t.rows.push(vec![TableCell::default(); t.cols()]);
            }
            while t.cols() < need_cols {
                t.col_aligns.push(Align::Left);
                if let Some(w) = &mut t.widths {
                    w.push(DEFAULT_WIDTH);
                }
            }
            t.square_up();
            for (dr, row) in grid.iter().enumerate() {
                for (dc, v) in row.iter().enumerate() {
                    t.rows[r0 + dr][c0 + dc].text = RichText::plain(v.clone());
                }
            }
        });
        if done {
            self.cells = None;
            let last = (r0 + grid.len() - 1, c0 + grid.iter().map(Vec::len).max().unwrap_or(1) - 1);
            if let Some(id) = self.cell_id(at.table, last.0, last.1) {
                let len = self.text_of(id).map_or(0, |t| t.len());
                self.sel = Some(Sel::caret(Pos { block: id, offset: len }));
            }
        }
        done
    }
}

/// Two tables' cells have the same ids.
fn same_ids(a: &Table, b: &Table) -> bool {
    a.rows.len() == b.rows.len() && a.rows.iter().zip(&b.rows).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.id == q.id))
}

/// A cell's text as one TSV field: line breaks as spaces, tabs as spaces.
fn tsv_field(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// Rows of tab-separated values (Numbers, Excel, Google Sheets copy so),
/// or of comma-separated ones (quoted fields allowed). `None` for text
/// that isn't a grid: one line without a tab or comma, or rows that
/// don't line up.
pub fn parse_grid(text: &str) -> Option<Vec<Vec<String>>> {
    let text = text.trim_end_matches(['\n', '\r']);
    if text.is_empty() {
        return None;
    }
    if text.contains('\t') {
        let rows: Vec<Vec<String>> = text.lines().map(|l| l.trim_end_matches('\r').split('\t').map(|c| c.trim().to_string()).collect()).collect();
        return Some(rows);
    }
    // CSV: more than one line, every line with the same number of fields
    // (more than one).
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 2 {
        return None;
    }
    let rows: Vec<Vec<String>> = lines.iter().map(|l| csv_fields(l.trim_end_matches('\r'))).collect();
    let n = rows[0].len();
    (n > 1 && rows.iter().all(|r| r.len() == n)).then_some(rows)
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(ch),
        }
    }
    out.push(cur.trim().to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    /// A paragraph "before", a table of `cells` (the first row the
    /// header), a paragraph "after".
    fn core(cells: &[&[&str]]) -> Core {
        let mut t = Table::empty(cells.len(), cells[0].len());
        for (r, row) in cells.iter().enumerate() {
            for (c, s) in row.iter().enumerate() {
                t.rows[r][c].text = RichText::plain(*s);
            }
        }
        let mut before = Block::new(BlockId(1), BlockKind::Text);
        before.text = RichText::plain("before");
        let table = Block::new(BlockId(2), BlockKind::Table(t));
        let mut after = Block::new(BlockId(3), BlockKind::Text);
        after.text = RichText::plain("after");
        let mut c = Core::new(Document { blocks: vec![before, table, after], ..Default::default() });
        c.caret_into(1, 0, 0);
        c
    }

    fn cell(c: &Core, r: usize, col: usize) -> String {
        c.table_at(1).unwrap().rows[r][col].text.text.clone()
    }

    fn at(c: &Core) -> Option<(usize, usize, usize)> {
        let p = c.sel?.caret;
        c.cell_at(p.block).map(|a| (a.row, a.col, p.offset))
    }

    fn table(c: &Core) -> &Table {
        c.table_at(1).unwrap()
    }

    #[test]
    fn every_cell_has_its_own_id() {
        let c = core(&[&["a", "b"], &["c", "d"]]);
        let mut ids: Vec<BlockId> = table(&c).rows.iter().flatten().map(|c| c.id).collect();
        ids.extend(c.doc.blocks.iter().map(|b| b.id));
        let n = ids.len();
        ids.sort_by_key(|i| i.0);
        ids.dedup();
        assert_eq!(ids.len(), n);
        let id = table(&c).rows[1][0].id;
        assert_eq!(c.cell_at(id), Some(CellAt { table: 1, row: 1, col: 0 }));
    }

    #[test]
    fn typing_and_marks_in_a_cell() {
        let mut c = core(&[&["", "b"], &["c", "d"]]);
        c.insert("he");
        c.insert("llo");
        assert_eq!(cell(&c, 0, 0), "hello");
        assert_eq!(at(&c), Some((0, 0, 5)));
        assert_eq!(c.doc.blocks[0].text.text, "before", "the paragraph untouched");
        // Select "ell", bold it.
        let id = table(&c).rows[0][0].id;
        c.set_sel(Sel { anchor: Pos { block: id, offset: 1 }, caret: Pos { block: id, offset: 4 } });
        c.toggle_mark(|m| m.bold, |m, v| m.bold = v);
        let rt = &table(&c).rows[0][0].text;
        assert!(rt.marks_at_run(2).bold && !rt.marks_at_run(0).bold, "{rt:?}");
        assert_eq!(c.selected_text(c.sel.unwrap()), "ell");
        // Typing over the selection replaces it, in the cell.
        c.insert("X");
        assert_eq!(cell(&c, 0, 0), "hXo");
        // ⇧Enter: a line break; Backspace at the start: nothing.
        c.line_break();
        assert_eq!(cell(&c, 0, 0), "hX\no");
        c.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
        c.backspace();
        assert_eq!(cell(&c, 0, 0), "hX\no");
        assert_eq!(c.doc.blocks.len(), 3);
        // Delete at the end of a cell: nothing either.
        c.set_sel(Sel::caret(Pos { block: id, offset: 5 }));
        c.delete_forward();
        assert_eq!(cell(&c, 0, 0), "hX\no");
        assert_eq!(cell(&c, 0, 1), "b");
    }

    #[test]
    fn undo_in_a_cell() {
        let mut c = core(&[&["", "b"], &["c", "d"]]);
        c.insert("a");
        c.insert("b");
        c.insert("c");
        assert_eq!(cell(&c, 0, 0), "abc");
        assert!(c.undo());
        assert_eq!(cell(&c, 0, 0), "", "typing is one step");
        assert!(c.redo());
        assert_eq!(cell(&c, 0, 0), "abc");
        c.backspace();
        assert_eq!(cell(&c, 0, 0), "ab");
        assert!(c.undo());
        assert_eq!(cell(&c, 0, 0), "abc");
        // A link in a cell.
        let id = table(&c).rows[0][0].id;
        c.insert_link(id, 0..3, "abc", "https://x.y");
        assert_eq!(table(&c).rows[0][0].text.marks_at_run(1).link.as_deref(), Some("https://x.y"));
        assert!(c.undo());
        assert!(table(&c).rows[0][0].text.marks_at_run(1).link.is_none());
        // The input method's replacement.
        c.replace_as_step(id, 1..2, "Z");
        assert_eq!(cell(&c, 0, 0), "aZc");
    }

    #[test]
    fn tab_moves_and_adds_a_row_at_the_end() {
        let mut c = core(&[&["a", "b"], &["c", "d"]]);
        c.cell_tab(false);
        assert_eq!(at(&c).map(|a| (a.0, a.1)), Some((0, 1)));
        assert_eq!(c.selected_text(c.sel.unwrap()), "b", "the cell's text selected");
        c.cell_tab(false);
        c.cell_tab(false);
        assert_eq!(at(&c).map(|a| (a.0, a.1)), Some((1, 1)));
        assert_eq!(table(&c).rows.len(), 2);
        c.cell_tab(false);
        assert_eq!(table(&c).rows.len(), 3, "Tab in the last cell: a row");
        assert_eq!(at(&c), Some((2, 0, 0)));
        assert!(table(&c).rows[2].iter().all(|x| x.id.0 != 0 && x.text.is_empty()));
        c.cell_tab(true);
        assert_eq!(at(&c).map(|a| (a.0, a.1)), Some((1, 1)));
        assert!(c.undo());
        assert_eq!(table(&c).rows.len(), 2, "the row was one step");
        // Enter: the cell below; in the last row, a row.
        c.caret_into(1, 0, 1);
        c.split();
        assert_eq!(at(&c), Some((1, 1, 0)));
        c.split();
        assert_eq!(table(&c).rows.len(), 3);
        assert_eq!(at(&c), Some((2, 1, 0)));
    }

    #[test]
    fn arrows_cross_cells_and_leave_the_table() {
        let mut c = core(&[&["ab", "c"], &["d", "e"]]);
        c.move_right();
        c.move_right();
        assert_eq!(at(&c), Some((0, 0, 2)));
        c.move_right();
        assert_eq!(at(&c), Some((0, 1, 0)), "past the end: the next cell");
        c.move_right();
        c.move_right();
        assert_eq!(at(&c), Some((1, 0, 0)), "row by row");
        c.move_left();
        assert_eq!(at(&c), Some((0, 1, 1)));
        c.move_down();
        assert_eq!(at(&c), Some((1, 1, 1)), "the same column below");
        c.move_down();
        assert_eq!(c.sel.unwrap().caret.block, BlockId(3), "out of the last row: the block after");
        c.move_up();
        assert_eq!(at(&c).map(|a| (a.0, a.1)), Some((1, 0)), "into the table from below: its last row");
        c.move_up();
        c.move_up();
        assert_eq!(c.sel.unwrap().caret.block, BlockId(1), "out of the first row: the block before");
        c.move_end();
        c.move_right();
        assert_eq!(at(&c), Some((0, 0, 0)), "from the block before: the first cell");
        c.caret_into(1, 1, 1);
        c.move_end();
        c.move_right();
        assert_eq!(c.sel.unwrap().caret, Pos { block: BlockId(3), offset: 0 });
        c.move_left();
        assert_eq!(at(&c), Some((1, 1, 1)), "into the last cell's end");
    }

    #[test]
    fn down_from_a_table_that_ends_the_note_adds_a_paragraph() {
        let mut c = core(&[&["a"], &["b"]]);
        c.doc.blocks.pop();
        c.caret_into(1, 1, 0);
        c.move_down();
        assert_eq!(c.doc.blocks.len(), 3);
        assert!(c.caret_cell().is_none());
        assert!(c.undo());
        assert_eq!(c.doc.blocks.len(), 2);
    }

    #[test]
    fn select_all_the_cell_then_the_table() {
        let mut c = core(&[&["ab", "c"], &["d", "e"]]);
        c.select_all();
        assert_eq!(c.selected_text(c.sel.unwrap()), "ab");
        assert!(c.cells.is_none());
        c.select_all();
        assert_eq!(c.cells_rect().map(|(_, r, cc)| (r, cc)), Some((0..2, 0..2)));
        assert_eq!(c.cells_tsv().as_deref(), Some("ab\tc\nd\te"));
        c.move_left();
        assert!(c.cells.is_none(), "a move ends it");
    }

    #[test]
    fn shift_arrows_past_the_edge_select_cells() {
        let mut c = core(&[&["ab", "c", "x"], &["d", "e", "y"]]);
        c.extend_right();
        assert_eq!(c.selected_text(c.sel.unwrap()), "a");
        assert!(c.cells.is_none());
        c.extend_right();
        c.extend_right();
        assert_eq!(c.cells_rect().map(|(_, r, cc)| (r, cc)), Some((0..1, 0..2)), "past the edge: cells");
        c.extend_down();
        assert_eq!(c.cells_rect().map(|(_, r, cc)| (r, cc)), Some((0..2, 0..2)));
        assert_eq!(c.cells_tsv().as_deref(), Some("ab\tc\nd\te"));
        let md = c.cells_markdown().unwrap();
        assert!(md.starts_with("| ab | c |"), "{md}");
        // Delete clears them; one undo brings them back.
        c.backspace();
        assert_eq!((cell(&c, 0, 0), cell(&c, 1, 1), cell(&c, 0, 2)), ("".into(), "".into(), "x".into()));
        assert!(c.undo());
        assert_eq!(cell(&c, 1, 1), "e");
        // Typing replaces the first cell.
        c.caret_into(1, 0, 0);
        c.select_cells_to(1, (0, 0), (1, 1));
        c.insert("Q");
        assert_eq!((cell(&c, 0, 0), cell(&c, 0, 1)), ("Q".into(), "c".into()));
        assert_eq!(at(&c), Some((0, 0, 1)));
    }

    #[test]
    fn row_and_column_operations() {
        let mut c = core(&[&["a", "b"], &["c", "d"], &["e", "f"]]);
        let texts = |c: &Core| -> Vec<Vec<String>> { table(c).rows.iter().map(|r| r.iter().map(|x| x.text.text.clone()).collect()).collect() };
        let s = |v: &[&[&str]]| -> Vec<Vec<String>> { v.iter().map(|r| r.iter().map(|x| x.to_string()).collect()).collect() };
        let start = texts(&c);
        let ops: Vec<(&str, Box<dyn Fn(&mut Core) -> bool>, Vec<Vec<String>>)> = vec![
            ("row above", Box::new(|c| c.table_insert_row(1, 1)), s(&[&["a", "b"], &["", ""], &["c", "d"], &["e", "f"]])),
            ("row at end", Box::new(|c| c.table_insert_row(1, 3)), s(&[&["a", "b"], &["c", "d"], &["e", "f"], &["", ""]])),
            ("col left", Box::new(|c| c.table_insert_col(1, 0)), s(&[&["", "a", "b"], &["", "c", "d"], &["", "e", "f"]])),
            ("col right", Box::new(|c| c.table_insert_col(1, 2)), s(&[&["a", "b", ""], &["c", "d", ""], &["e", "f", ""]])),
            ("delete row", Box::new(|c| c.table_delete_rows(1, 1..2)), s(&[&["a", "b"], &["e", "f"]])),
            ("delete col", Box::new(|c| c.table_delete_cols(1, 0..1)), s(&[&["b"], &["d"], &["f"]])),
            ("row up", Box::new(|c| c.table_move_rows(1, 2..3, -1)), s(&[&["a", "b"], &["e", "f"], &["c", "d"]])),
            ("rows down", Box::new(|c| c.table_move_rows(1, 0..2, 1)), s(&[&["e", "f"], &["a", "b"], &["c", "d"]])),
            ("col right", Box::new(|c| c.table_move_cols(1, 0..1, 1)), s(&[&["b", "a"], &["d", "c"], &["f", "e"]])),
            ("dup row", Box::new(|c| c.table_duplicate_rows(1, 0..1)), s(&[&["a", "b"], &["a", "b"], &["c", "d"], &["e", "f"]])),
            ("dup col", Box::new(|c| c.table_duplicate_cols(1, 1..2)), s(&[&["a", "b", "b"], &["c", "d", "d"], &["e", "f", "f"]])),
        ];
        for (name, op, want) in ops {
            assert!(op(&mut c), "{name}");
            assert_eq!(texts(&c), want, "{name}");
            let t = table(&c);
            assert!(t.rows.iter().all(|r| r.len() == t.cols()), "{name}: every row as long");
            let mut ids: Vec<u64> = t.rows.iter().flatten().map(|x| x.id.0).collect();
            let n = ids.len();
            ids.sort();
            ids.dedup();
            assert!(ids.len() == n && ids[0] != 0, "{name}: ids unique");
            assert!(c.undo(), "{name}");
            assert_eq!(texts(&c), start, "{name}: one undo step");
        }
        // Not past the edges, not the last row or column.
        assert!(!c.table_move_rows(1, 0..1, -1));
        assert!(!c.table_move_cols(1, 1..2, 1));
        assert!(!c.table_delete_rows(1, 0..3));
        assert!(!c.table_delete_cols(1, 0..2));
        // Align, widths, header, distribute.
        assert!(c.table_align(1, 0..2, Align::Center));
        assert_eq!(table(&c).col_aligns, vec![Align::Center; 2]);
        assert!(c.table_set_width(1, 0, 200., &[100., 140.]));
        assert_eq!(table(&c).widths, Some(vec![200., 140.]));
        assert!(c.table_distribute(1, &[200., 140.]));
        assert_eq!(table(&c).widths, Some(vec![170., 170.]));
        assert!(c.table_toggle_header(1));
        assert!(!table(&c).header);
        for _ in 0..4 {
            assert!(c.undo());
        }
        assert_eq!(*table(&c), Table { col_aligns: vec![Align::Left; 2], ..table(&c).clone() });
        assert!(table(&c).header && table(&c).widths.is_none());
        assert!(c.table_delete(1));
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.sel.unwrap().caret.block, BlockId(3));
        assert!(c.undo());
        assert!(c.table_at(1).is_some());
    }

    #[test]
    fn tsv_and_csv_pasted_into_a_cell_fill_cells() {
        let mut c = core(&[&["a", "b"], &["c", "d"]]);
        c.caret_into(1, 1, 1);
        c.paste("1\t2\t3\n4\t5\t6\n");
        let t = table(&c);
        assert_eq!((t.rows.len(), t.cols()), (3, 4), "grown to fit");
        assert_eq!(cell(&c, 1, 1), "1");
        assert_eq!(cell(&c, 2, 3), "6");
        assert_eq!(cell(&c, 0, 0), "a");
        assert!(t.rows.iter().all(|r| r.len() == 4));
        assert_eq!(at(&c), Some((2, 3, 1)));
        assert!(c.undo());
        assert_eq!((table(&c).rows.len(), table(&c).cols()), (2, 2), "one step");
        c.caret_into(1, 0, 0);
        c.paste("x,\"y, z\"\n1,2");
        assert_eq!((cell(&c, 0, 0), cell(&c, 0, 1), cell(&c, 1, 1)), ("x".into(), "y, z".into(), "2".into()));
        // Plain text goes in the cell; its lines as line breaks.
        c.caret_into(1, 0, 0);
        c.paste("one\ntwo");
        assert_eq!(cell(&c, 0, 0), "one\ntwox");
        assert_eq!(parse_grid("just, one line"), None);
    }

    #[test]
    fn a_pipe_row_and_enter_makes_a_table() {
        let mut c = Core::new(Document { blocks: vec![Block::new(BlockId(1), BlockKind::Text)], ..Default::default() });
        c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 0 }));
        c.insert("| a | b |");
        c.split();
        let t = c.table_at(0).expect("a table");
        assert_eq!((t.rows.len(), t.cols()), (2, 2));
        assert_eq!(t.rows[0][1].text.text, "b");
        assert_eq!(c.caret_cell().map(|a| (a.row, a.col)), Some((1, 0)));
        assert_eq!(c.doc.blocks.len(), 2, "a paragraph after it");
        assert!(c.undo());
        assert_eq!(c.doc.blocks[0].text.text, "| a | b |");
        // /table: 3 × 3 in place of the empty paragraph.
        let mut c = Core::new(Document { blocks: vec![Block::new(BlockId(1), BlockKind::Text)], ..Default::default() });
        c.set_sel(Sel::caret(Pos { block: BlockId(1), offset: 0 }));
        c.insert_table(3, 3);
        let t = c.table_at(0).expect("a table");
        assert_eq!((t.rows.len(), t.cols(), t.header), (3, 3, true));
        assert_eq!(c.caret_cell().map(|a| (a.row, a.col)), Some((0, 0)));
        assert!(c.undo());
        assert!(c.table_at(0).is_none());
    }

    #[test]
    fn a_markdown_table_pasted_outside_a_table_is_a_table() {
        let mut c = core(&[&["a"]]);
        let md = {
            c.select_all();
            c.select_all();
            c.cells_markdown().unwrap()
        };
        c.set_sel(Sel::caret(Pos { block: BlockId(3), offset: 5 }));
        c.paste(&format!("{md}\n"));
        c.paste("| x | y |\n|---|---|\n| 1 | 2 |\n");
        let tables: Vec<usize> = (0..c.doc.blocks.len()).filter(|&i| c.table_at(i).is_some()).collect();
        assert_eq!(tables.len(), 3, "{:?}", c.doc.blocks.iter().map(|b| &b.kind).collect::<Vec<_>>());
        let t = c.table_at(*tables.last().unwrap()).unwrap();
        assert_eq!(t.rows[1][1].text.text, "2");
        assert!(t.rows.iter().flatten().all(|x| c.cell_at(x.id).is_some()), "pasted cells have ids");
        assert!(c.undo());
        assert_eq!((0..c.doc.blocks.len()).filter(|&i| c.table_at(i).is_some()).count(), 2);
    }

    /// Random keys and table operations: no panic, every row as long as
    /// the table is wide, and the caret always somewhere that exists.
    #[test]
    fn random_table_edits_keep_the_table_whole() {
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..200 {
            let mut c = core(&[&["a", "bé"], &["👍", ""], &["x", "y"]]);
            for step in 0..120 {
                let i = c.doc.blocks.iter().position(|b| matches!(b.kind, BlockKind::Table(_)));
                let (rows, cols) = i.and_then(|i| c.table_at(i)).map_or((1, 1), |t| (t.rows.len(), t.cols()));
                let (r, k) = (rand(rows + 1), rand(cols + 1));
                let choice = rand(30);
                match (choice, i) {
                    (0, Some(i)) => drop(c.table_insert_row(i, r)),
                    (1, Some(i)) => drop(c.table_insert_col(i, k)),
                    (2, Some(i)) => drop(c.table_delete_rows(i, r.min(rows - 1)..(r + 1).min(rows))),
                    (3, Some(i)) => drop(c.table_delete_cols(i, k.min(cols - 1)..(k + 1).min(cols))),
                    (4, Some(i)) => drop(c.table_move_rows(i, r.min(rows - 1)..(r + 1).min(rows), if rand(2) == 0 { -1 } else { 1 })),
                    (5, Some(i)) => drop(c.table_move_cols(i, k.min(cols - 1)..(k + 1).min(cols), if rand(2) == 0 { -1 } else { 1 })),
                    (6, Some(i)) => drop(c.table_duplicate_rows(i, 0..1)),
                    (7, Some(i)) => drop(c.table_duplicate_cols(i, 0..1)),
                    (8, Some(i)) => c.caret_into(i, r, k),
                    (9, _) => c.insert("q"),
                    (10, _) => c.backspace(),
                    (11, _) => c.delete_forward(),
                    (12, _) => c.split(),
                    (13, _) => c.line_break(),
                    (14, _) => drop(c.cell_tab(rand(2) == 0)),
                    (15, _) => c.move_left(),
                    (16, _) => c.move_right(),
                    (17, _) => c.move_up(),
                    (18, _) => c.move_down(),
                    (19, _) => c.extend_right(),
                    (20, _) => c.extend_down(),
                    (21, _) => c.select_all(),
                    (22, _) => c.paste("1\t2\n3\t4"),
                    (23, _) => {
                        c.undo();
                    }
                    (24, _) => {
                        c.redo();
                    }
                    (25, _) => c.toggle_mark(|m| m.bold, |m, v| m.bold = v),
                    (26, _) => c.extend_left(),
                    (27, Some(i)) => drop(c.table_toggle_header(i)),
                    (28, _) => c.delete_word_back(),
                    _ => c.insert("é"),
                }
                for (bi, b) in c.doc.blocks.iter().enumerate() {
                    if let BlockKind::Table(t) = &b.kind {
                        assert!(!t.rows.is_empty() && t.cols() > 0, "round {round} step {step}: empty table at {bi}");
                        assert!(t.rows.iter().all(|row| row.len() == t.cols()), "round {round} step {step}: a row lost a cell");
                        assert!(t.rows.iter().flatten().all(|x| x.id.0 != 0), "round {round} step {step}: a cell without an id");
                    }
                }
                if let Some(s) = c.sel {
                    for p in [s.anchor, s.caret] {
                        let t = c.text_of(p.block).unwrap_or_else(|| panic!("round {round} step {step} op {choice}: caret nowhere"));
                        assert!(p.offset <= t.len() && t.text.is_char_boundary(p.offset), "round {round} step {step} op {choice}: caret off its text {p:?} {:?} {:?}", t.text, c.sel);
                    }
                }
                if let Some((ti, rr, cc)) = c.cells_rect() {
                    let t = c.table_at(ti).unwrap();
                    assert!(rr.end <= t.rows.len() && cc.end <= t.cols());
                }
            }
        }
    }
}
