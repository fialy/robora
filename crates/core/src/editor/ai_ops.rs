//! The AI's edits where you are (`docs/design/ai-control.md` §1, "Edit
//! where you are"): Markdown already parsed into blocks goes in at the
//! cursor, over the selection, or after a block. Each is one undo step.
//! New blocks get new random ids; the blocks around keep theirs.

use super::*;
use crate::{Block, BlockKind};

impl Core {
    /// `blocks` at the cursor, as a paste puts them (a paragraph joins
    /// the text there, other blocks split it); a selection stays, and the
    /// blocks go at its cursor end. The cursor ends after them.
    pub fn insert_at_cursor(&mut self, blocks: Vec<Block>) -> Result<(), String> {
        let sel = self.sel.ok_or("there's no cursor in the note; nothing was changed")?;
        self.check_target(&blocks)?;
        self.sel = Some(Sel::caret(sel.caret));
        self.splice_at_cursor(blocks);
        Ok(())
    }

    /// `blocks` at the cursor, as `insert_at_cursor`; but if the cursor's
    /// block is gone or shorter than its offset (a sync, another pane
    /// changed it since), after the note's last block, as their own
    /// blocks (`add_after`). `true` when at the end.
    pub fn insert_at_cursor_or_end(&mut self, blocks: Vec<Block>) -> Result<bool, String> {
        let sel = self.sel.ok_or("there's no cursor in the note; nothing was changed")?;
        let here = |p: Pos| match self.block_index(p.block) {
            Some(i) => self.doc.blocks[i].text.text.is_char_boundary(p.offset),
            None => self.text_of(p.block).is_some_and(|t| t.text.is_char_boundary(p.offset)),
        };
        if here(sel.caret) {
            return self.insert_at_cursor(blocks).map(|()| false);
        }
        match self.doc.blocks.last().map(|b| b.id) {
            Some(last) => self.add_after(last, blocks).map(|()| true),
            None => {
                self.sel = None;
                self.check_target(&blocks)?;
                self.doc.blocks.push(Block::new(crate::BlockId(crate::block::random_block_id()), BlockKind::Text));
                let first = self.doc.blocks[0].id;
                self.sel = Some(Sel::caret(Pos { block: first, offset: 0 }));
                self.insert_at_cursor(blocks).map(|()| true)
            }
        }
    }

    /// `blocks` in place of the selection (empty: the selection deleted).
    pub fn replace_selection(&mut self, blocks: Vec<Block>) -> Result<(), String> {
        let sel = self.sel.filter(|s| !s.is_collapsed()).ok_or("nothing is selected; nothing was changed")?;
        if self.cell_at(sel.caret.block).is_some() || self.cell_at(sel.anchor.block).is_some() {
            return Err(IN_CELL.into());
        }
        self.reset_coalesce();
        self.end_group();
        self.checkpoint();
        self.cells = None;
        self.pending_marks = None;
        let start = self.apply_delete_range(sel);
        self.sel = Some(Sel::caret(start));
        if !blocks.is_empty() {
            self.paste_target();
            self.paste_blocks_here(blocks);
        }
        self.reset_coalesce();
        Ok(())
    }

    /// `blocks` right after block `after` (a top-level one), at its depth.
    /// The cursor stays where it is.
    pub fn add_after(&mut self, after: BlockId, mut blocks: Vec<Block>) -> Result<(), String> {
        let i = self.block_index(after).ok_or("no such block in the open note; nothing was changed")?;
        if blocks.is_empty() {
            return Err(NOTHING.into());
        }
        self.reset_coalesce();
        self.end_group();
        self.checkpoint();
        let depth = self.doc.blocks[i].depth;
        for b in &mut blocks {
            self.restamp(b, depth);
        }
        self.doc.blocks.splice(i + 1..i + 1, blocks);
        self.ensure_cell_ids();
        Ok(())
    }

    /// Why `blocks` can't go in at the cursor, if they can't.
    fn check_target(&self, blocks: &[Block]) -> Result<(), String> {
        if blocks.is_empty() {
            return Err(NOTHING.into());
        }
        if self.caret_cell().is_some() {
            return Err(IN_CELL.into());
        }
        Ok(())
    }

    /// One step: `blocks` spliced in at the collapsed cursor.
    fn splice_at_cursor(&mut self, blocks: Vec<Block>) {
        self.reset_coalesce();
        self.end_group();
        self.checkpoint();
        self.pending_marks = None;
        self.paste_target();
        self.paste_blocks_here(blocks);
        self.reset_coalesce();
    }

    /// After `paste_target`: in a code block, the blocks' text as it is;
    /// elsewhere, spliced in as a paste does.
    fn paste_blocks_here(&mut self, blocks: Vec<Block>) {
        let in_code = self
            .sel
            .and_then(|s| self.block_index(s.caret.block))
            .is_some_and(|i| matches!(self.doc.blocks[i].kind, BlockKind::Code { .. }));
        if in_code {
            let text = blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("\n");
            self.insert_at_caret(&text);
        } else {
            self.paste_markdown_blocks(blocks);
        }
    }

    /// A block about to go in: a new random id (its children too), no
    /// anchor, at `depth` more.
    fn restamp(&mut self, b: &mut Block, depth: u8) {
        b.id = self.fresh_id();
        b.anchor = None;
        b.depth = (b.depth + depth).min(16);
        for ch in &mut b.children {
            self.restamp(ch, 0);
        }
    }
}

const NOTHING: &str = "nothing to add; nothing was changed";
const IN_CELL: &str = "the cursor is in a table cell; use edit.add_after for blocks after the table; nothing was changed";

#[cfg(test)]
#[path = "ai_ops_tests.rs"]
mod tests;
