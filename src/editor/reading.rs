//! Where he's reading in a note, kept as a sync round shows the note again
//! (`Workspace::show_doc_keeping`).

use super::Editor;
use gpui::{ListOffset, px};
use learning_skills_core::BlockId;

/// The rows as they were on screen.
pub(crate) struct Reading {
    top: ListOffset,
    /// The note's blocks; row 0 of the list is the title, so block `i` is
    /// row `i + 1`.
    blocks: Vec<BlockId>,
    /// The first block below the window.
    below: usize,
}

impl Editor {
    pub(crate) fn reading(&self) -> Reading {
        let top = self.list.logical_scroll_top();
        let blocks: Vec<BlockId> = self.list_blocks.iter().map(|b| b.id).collect();
        // From the rows drawn: the list itself has only guessed heights
        // just after a note was shown.
        let (text, boxes) = (self.text_cache.borrow(), self.images.boxes.borrow());
        let last = blocks.iter().rposition(|b| text.contains_key(b) || boxes.contains_key(b)).map_or(0, |i| i + 1);
        // (The one at the top counts, drawn yet or not.)
        let below = last.max(top.item_ix).min(blocks.len());
        Reading { top, below, blocks }
    }

    /// Scrolls the same note, shown again, to where `was` had it: the row
    /// at the top at the same height; if it's gone, the next one that was
    /// on screen; if they all are, the nearest one before. With the title
    /// on screen, the note's top.
    ///
    /// `field`: a block with a field being typed in, which has to stay in
    /// sight. The row at the top is then one that still leads straight to
    /// it: with new lines in between, a later one.
    pub(crate) fn keep_reading(&mut self, was: Reading, field: Option<BlockId>) {
        let now: Vec<BlockId> = self.core.doc.blocks.iter().map(|b| b.id).collect();
        let place = |id: BlockId| now.iter().position(|&b| b == id);
        let ends = field.and_then(|f| Some((was.blocks.iter().position(|&b| b == f)?, place(f)?)));
        // From `i` before and `j` now, the same rows down to the field.
        let leads = |i: usize, j: usize| ends.is_none_or(|(a, b)| i <= a && j <= b && was.blocks[i..=a] == now[j..=b]);
        let top = was.top.item_ix;
        let to = if top == 0 && leads(0, 0) {
            was.top
        } else if top > was.blocks.len() {
            // Only what's under the note (its backlinks) was on screen.
            ListOffset { item_ix: now.len() + 1, ..was.top }
        } else {
            let first = top.saturating_sub(1);
            let row = |i: usize| place(was.blocks[i]).filter(|&j| leads(i, j)).map(|j| (i, j));
            let found = (first..was.below).find_map(row).or_else(|| (0..first).rev().find_map(row));
            match found {
                Some((i, j)) if i + 1 == top => ListOffset { item_ix: j + 1, ..was.top },
                Some((_, j)) => ListOffset { item_ix: j + 1, offset_in_item: px(0.) },
                None => return,
            }
        };
        self.list.scroll_to(to);
    }
}
