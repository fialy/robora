//! Caret navigation — pure sel updates, never checkpoint. `move_*` collapses
//! the selection; `extend_*` keeps the anchor and only moves the caret.

use super::{Core, Pos, Sel};

impl Core {
    pub fn set_sel(&mut self, sel: Sel) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        self.sel = Some(sel);
    }

    pub fn move_left(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        let Some(sel) = self.sel else { return };
        // Left on a range: collapse to its start (standard behavior).
        if !sel.is_collapsed() {
            let (start, _) = self.ordered(sel);
            self.sel = Some(Sel::caret(start));
            return;
        }
        let new = self.step_left(sel.caret);
        self.sel = Some(Sel::caret(new));
    }

    pub fn move_right(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        let Some(sel) = self.sel else { return };
        if !sel.is_collapsed() {
            let (_, end) = self.ordered(sel);
            self.sel = Some(Sel::caret(end));
            return;
        }
        let new = self.step_right(sel.caret);
        self.sel = Some(Sel::caret(new));
    }

    pub fn move_up(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        let Some(sel) = self.sel else { return };
        let new = self.step_up(sel.caret);
        self.sel = Some(Sel::caret(new));
    }

    pub fn move_down(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        // Out of a table that ends the note: a paragraph to go to.
        if self.cell_down_out() {
            return;
        }
        let Some(sel) = self.sel else { return };
        let new = self.step_down(sel.caret);
        self.sel = Some(Sel::caret(new));
    }

    pub fn move_home(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        let Some(sel) = self.sel else { return };
        self.sel = Some(Sel::caret(Pos { block: sel.caret.block, offset: 0 }));
    }

    pub fn move_end(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        self.cells = None;
        let Some(sel) = self.sel else { return };
        let Some(len) = self.text_of(sel.caret.block).map(|t| t.len()) else { return };
        self.sel = Some(Sel::caret(Pos { block: sel.caret.block, offset: len }));
    }

    // Shift-arrow equivalents — same target, anchor preserved.

    pub fn extend_left(&mut self)  { self.extend_with(|s, p| s.step_left(p)); }
    pub fn extend_right(&mut self) { self.extend_with(|s, p| s.step_right(p)); }
    pub fn extend_up(&mut self)    { self.extend_with(|s, p| s.step_up(p)); }
    pub fn extend_down(&mut self)  { self.extend_with(|s, p| s.step_down(p)); }
    pub fn extend_home(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        let Some(mut sel) = self.sel else { return };
        sel.caret.offset = 0;
        self.sel = Some(sel);
    }
    pub fn extend_end(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        let Some(mut sel) = self.sel else { return };
        let Some(len) = self.text_of(sel.caret.block).map(|t| t.len()) else { return };
        sel.caret.offset = len;
        self.sel = Some(sel);
    }

    fn extend_with(&mut self, step: impl Fn(&Self, Pos) -> Pos) {
        self.reset_coalesce();
        self.pending_marks = None;
        let Some(mut sel) = self.sel else { return };
        let to = step(self, sel.caret);
        // From a cell, a selection stays in it; past its edge it becomes
        // a rectangle of cells (`extend_cells`).
        if let Some(at) = self.cell_at(sel.anchor.block) {
            if self.cells.is_some() || to.block != sel.anchor.block {
                let (dr, dc) = match self.cell_at(to.block) {
                    Some(t) if t.table == at.table => ((t.row as isize - at.row as isize).signum(), (t.col as isize - at.col as isize).signum()),
                    _ => {
                        let down = self.pos_cmp(to, sel.caret).is_gt();
                        (if down { 1 } else { -1 }, 0)
                    }
                };
                // Within a row, a step past the cell is a column; else a row.
                let (dr, dc) = if dr != 0 && self.cells.is_none() && dc != 0 { (0, dc) } else { (dr, dc) };
                self.extend_cells(dr, if dr != 0 { 0 } else { dc });
                return;
            }
        }
        sel.caret = self.past_table(sel.caret, to);
        self.sel = Some(sel);
    }

    // ---- words ----

    /// ⌥←: to the start of the word before the caret (from a selection's
    /// start); at a block's start, into the end of the previous block.
    pub fn move_word_left(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        let Some(sel) = self.sel else { return };
        let (start, _) = self.ordered(sel);
        self.sel = Some(Sel::caret(self.word_left(start)));
    }

    /// ⌥→: to the end of the word after the caret (from a selection's end).
    pub fn move_word_right(&mut self) {
        self.reset_coalesce();
        self.pending_marks = None;
        let Some(sel) = self.sel else { return };
        let (_, end) = self.ordered(sel);
        self.sel = Some(Sel::caret(self.word_right(end)));
    }

    pub fn extend_word_left(&mut self)  { self.extend_with(|s, p| s.word_left(p)); }
    pub fn extend_word_right(&mut self) { self.extend_with(|s, p| s.word_right(p)); }

    pub(crate) fn word_left(&self, p: Pos) -> Pos {
        let Some(text) = self.text_of(p.block) else { return p };
        if p.offset == 0 {
            return self.step_left(p);
        }
        let o = super::sel::prev_word(&text.text, p.offset);
        Pos { block: p.block, offset: o }
    }

    pub(crate) fn word_right(&self, p: Pos) -> Pos {
        let Some(text) = self.text_of(p.block).map(|t| &t.text) else { return p };
        if p.offset >= text.len() {
            return self.step_right(p);
        }
        Pos { block: p.block, offset: super::sel::next_word(text, p.offset) }
    }

    // ---- the whole document ----

    /// ⌘↑: the first block's start.
    pub fn move_doc_start(&mut self) {
        if let Some(p) = self.doc_start() {
            self.set_sel(Sel::caret(p));
        }
    }

    /// ⌘↓: the last block's end.
    pub fn move_doc_end(&mut self) {
        if let Some(p) = self.doc_end() {
            self.set_sel(Sel::caret(p));
        }
    }

    pub fn extend_doc_start(&mut self) {
        if let Some(p) = self.doc_start() {
            self.extend_with(|_, _| p);
        }
    }

    pub fn extend_doc_end(&mut self) {
        if let Some(p) = self.doc_end() {
            self.extend_with(|_, _| p);
        }
    }

    /// ⌘A: the caret block's text; the whole note if that's already
    /// selected (or the selection spans blocks, or the block is empty).
    pub fn select_all(&mut self) {
        if self.cell_select_all() {
            return;
        }
        let Some(sel) = self.sel else {
            if let (Some(a), Some(b)) = (self.doc_start(), self.doc_end()) {
                self.set_sel(Sel { anchor: a, caret: b });
            }
            return;
        };
        let block = sel.caret.block;
        let len = self.block_index(block).map_or(0, |i| self.doc.blocks[i].text.len());
        let (start, end) = self.ordered(sel);
        let whole_block = start == Pos { block, offset: 0 } && end == Pos { block, offset: len };
        if whole_block || start.block != end.block {
            if let (Some(a), Some(b)) = (self.doc_start(), self.doc_end()) {
                self.set_sel(Sel { anchor: a, caret: b });
            }
        } else {
            self.set_sel(Sel { anchor: Pos { block, offset: 0 }, caret: Pos { block, offset: len } });
        }
    }

    fn doc_start(&self) -> Option<Pos> {
        self.start_of_block(0)
    }

    fn doc_end(&self) -> Option<Pos> {
        self.end_of_block(self.doc.blocks.len().checked_sub(1)?)
    }

    // ---- shared stepping helpers (also used by extend_*) ----

    // A table's cells: left and right go cell by cell (row by row), up
    // and down to the same column; out of the first or last into the
    // blocks around the table. Into a table from outside: its first or
    // last cell.

    fn step_left(&self, p: Pos) -> Pos {
        if let Some(at) = self.cell_at(p.block) {
            if p.offset > 0 {
                let t = &self.text_of(p.block).map(|t| t.text.as_str()).unwrap_or("");
                return Pos { block: p.block, offset: super::sel::step_back(t, p.offset) };
            }
            return self.cell_step_left(at).unwrap_or(p);
        }
        let Some(idx) = self.block_index(p.block) else { return p };
        // A solid block is one step, whatever text it has.
        if p.offset > 0 && !self.doc.blocks[idx].kind.is_atomic() {
            let o = super::sel::step_back(&self.doc.blocks[idx].text.text, p.offset);
            Pos { block: p.block, offset: o }
        } else if idx > 0 {
            self.end_of_block(idx - 1).unwrap_or(p)
        } else {
            p
        }
    }

    fn step_right(&self, p: Pos) -> Pos {
        if let Some(at) = self.cell_at(p.block) {
            let t = self.text_of(p.block).map(|t| t.text.as_str()).unwrap_or("");
            if p.offset < t.len() {
                return Pos { block: p.block, offset: super::sel::step_forward(t, p.offset) };
            }
            return self.cell_step_right(at).unwrap_or(p);
        }
        let Some(idx) = self.block_index(p.block) else { return p };
        let len = if self.doc.blocks[idx].kind.is_atomic() { 0 } else { self.doc.blocks[idx].text.text.len() };
        if p.offset < len {
            let o = super::sel::step_forward(&self.doc.blocks[idx].text.text, p.offset);
            Pos { block: p.block, offset: o }
        } else if idx + 1 < self.doc.blocks.len() {
            self.start_of_block(idx + 1).unwrap_or(p)
        } else {
            p
        }
    }

    /// Up / down preserve byte offset and clamp to a char boundary. True
    /// visual column needs text measurement — out of scope for v0.
    fn step_up(&self, p: Pos) -> Pos {
        if let Some(at) = self.cell_at(p.block) {
            return self.cell_step_vertical(at, p.offset, false).unwrap_or(p);
        }
        let Some(idx) = self.block_index(p.block) else { return p };
        if idx == 0 {
            return Pos { block: p.block, offset: 0 };
        }
        if let Some(t) = self.table_at(idx - 1)
            && let Some(c) = t.rows.last().and_then(|r| r.first())
        {
            return Pos { block: c.id, offset: super::sel::clamp_boundary(&c.text.text, p.offset.min(c.text.len())) };
        }
        let target = &self.doc.blocks[idx - 1];
        let o = super::sel::clamp_boundary(&target.text.text, p.offset);
        Pos { block: target.id, offset: o }
    }

    fn step_down(&self, p: Pos) -> Pos {
        if let Some(at) = self.cell_at(p.block) {
            return self.cell_step_vertical(at, p.offset, true).unwrap_or(p);
        }
        let Some(idx) = self.block_index(p.block) else { return p };
        if idx + 1 >= self.doc.blocks.len() {
            let len = self.doc.blocks[idx].text.text.len();
            return Pos { block: p.block, offset: len };
        }
        if let Some(t) = self.table_at(idx + 1)
            && let Some(c) = t.rows.first().and_then(|r| r.first())
        {
            return Pos { block: c.id, offset: super::sel::clamp_boundary(&c.text.text, p.offset.min(c.text.len())) };
        }
        let target = &self.doc.blocks[idx + 1];
        let o = super::sel::clamp_boundary(&target.text.text, p.offset);
        Pos { block: target.id, offset: o }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(id: crate::BlockId, offset: usize) -> Pos {
        Pos { block: id, offset }
    }

    #[test]
    fn left_within_block_then_cross_boundary() {
        let mut c = Core::empty();
        c.insert("ab");
        c.split();
        c.insert("cd");
        let b1 = c.doc.blocks[1].id;
        c.set_sel(Sel::caret(pos(b1, 0)));
        c.move_left();
        assert_eq!(c.sel.unwrap().caret.block, c.doc.blocks[0].id);
        assert_eq!(c.sel.unwrap().caret.offset, 2);
    }

    #[test]
    fn right_crosses_to_next_block() {
        let mut c = Core::empty();
        c.insert("abc");
        let b0 = c.doc.blocks[0].id;
        c.split();
        c.insert("d");
        let b1 = c.doc.blocks[1].id;
        c.set_sel(Sel::caret(pos(b0, 3)));
        c.move_right();
        assert_eq!(c.sel.unwrap().caret.block, b1);
        assert_eq!(c.sel.unwrap().caret.offset, 0);
    }

    #[test]
    fn home_end_jump_within_block() {
        let mut c = Core::empty();
        c.insert("hello");
        c.move_home();
        assert_eq!(c.sel.unwrap().caret.offset, 0);
        c.move_end();
        assert_eq!(c.sel.unwrap().caret.offset, 5);
    }

    #[test]
    fn extend_right_grows_selection() {
        let mut c = Core::empty();
        c.insert("hello");
        c.move_home();
        c.extend_right();
        c.extend_right();
        let sel = c.sel.unwrap();
        assert_eq!(sel.anchor.offset, 0);
        assert_eq!(sel.caret.offset, 2);
        assert!(!sel.is_collapsed());
    }

    #[test]
    fn move_after_extend_collapses() {
        let mut c = Core::empty();
        c.insert("hello");
        c.move_home();
        c.extend_right();
        c.extend_right();
        c.move_right(); // should collapse
        assert!(c.sel.unwrap().is_collapsed());
    }

    #[test]
    fn word_moves_cross_block_boundaries() {
        let mut c = Core::empty();
        c.insert("caf\u{e9} au");
        c.split();
        c.insert("lait");
        let (b0, b1) = (c.doc.blocks[0].id, c.doc.blocks[1].id);
        c.set_sel(Sel::caret(pos(b1, 0)));
        c.move_word_left(); // at the start: into the previous block's end
        assert_eq!(c.sel.unwrap().caret, pos(b0, 8));
        c.move_word_left();
        assert_eq!(c.sel.unwrap().caret, pos(b0, 6));
        c.move_word_right();
        c.move_word_right(); // at the end: into the next block's start
        assert_eq!(c.sel.unwrap().caret, pos(b1, 0));
        c.extend_word_right();
        let s = c.sel.unwrap();
        assert_eq!((s.anchor, s.caret), (pos(b1, 0), pos(b1, 4)));
    }

    #[test]
    fn doc_start_end_and_select_all() {
        let mut c = Core::empty();
        c.insert("one");
        c.split();
        c.insert("two");
        c.split();
        c.insert("three");
        let (b0, b1, b2) = (c.doc.blocks[0].id, c.doc.blocks[1].id, c.doc.blocks[2].id);
        c.set_sel(Sel::caret(pos(b1, 1)));
        c.extend_doc_end();
        assert_eq!(c.sel.unwrap().anchor, pos(b1, 1));
        assert_eq!(c.sel.unwrap().caret, pos(b2, 5));
        c.move_doc_start();
        assert_eq!(c.sel, Some(Sel::caret(pos(b0, 0))));
        // ⌘A: the block, then the note.
        c.set_sel(Sel::caret(pos(b1, 1)));
        c.select_all();
        assert_eq!(c.sel, Some(Sel { anchor: pos(b1, 0), caret: pos(b1, 3) }));
        c.select_all();
        assert_eq!(c.sel, Some(Sel { anchor: pos(b0, 0), caret: pos(b2, 5) }));
        // Already the whole block: straight to the note.
        c.set_sel(Sel { anchor: pos(b2, 5), caret: pos(b2, 0) });
        c.select_all();
        assert_eq!(c.sel, Some(Sel { anchor: pos(b0, 0), caret: pos(b2, 5) }));
    }
}
