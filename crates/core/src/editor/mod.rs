//! The editing engine. All structural changes go through `Core` so they
//! can be checkpointed and undone. `sel` is part of the snapshot so undo
//! restores the caret along with the document.
//!
//! Edit coalescing: consecutive `insert` / `backspace` / `delete_forward`
//! on the same block within `COALESCE_MS` collapse into one undo step.
//! Nav, structural ops, undo/redo, and block-boundary merges reset it.

pub mod cells;
mod ai_ops;
mod nav;
mod ops;
mod sel;
pub mod vim;
#[cfg(test)]
mod vim_tests;
#[cfg(test)]
mod ai_edit_tests;
#[cfg(test)]
mod adopt_tests;
#[cfg(test)]
mod recording_tests;
#[cfg(test)]
mod move_blocks_tests;
#[cfg(test)]
mod place_tests;

pub use cells::{CellAt, CellSel, parse_grid};
pub use sel::{Pos, Sel, next_word, prev_word, step_back, step_forward, word_at};

/// Where blocks that arrive later (pictures stored in the background) go,
/// by block id: edits made meanwhile don't move it (`Core::place_for`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastePlace {
    /// Before this block (dropped above it).
    Before(BlockId),
    /// After this block, or in place of it if it's still an empty
    /// paragraph (pasted with the caret in it).
    After(BlockId),
    /// At the end of the note.
    End,
}

use crate::{Block, BlockId, BlockKind, Document, Marks};
use std::sync::Arc;
use std::time::Instant;

/// Consecutive edits within this window (and of the same `EditKind` on the
/// same block) collapse into one undo step.
const COALESCE_MS: u128 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditKind {
    Insert,
    Backspace,
    DeleteForward,
}

#[derive(Clone, Copy)]
struct LastEdit {
    kind: EditKind,
    block: BlockId,
    at: Instant,
}

/// Cloned only to hand a note to another view of it (`adopt`).
#[derive(Clone)]
pub struct Core {
    pub doc: Document,
    pub sel: Option<Sel>,
    /// Shared with another view of the note (`adopt`), not copied: a
    /// step changed here (`end_recording`) is copied first.
    undo: Vec<Arc<Snap>>,
    redo: Vec<Arc<Snap>>,
    last_edit: Option<LastEdit>,
    /// Marks for the next typed text, overriding `marks_at`. Set right after
    /// an inline Markdown shortcut converts (`**x**` etc.) so typing after it
    /// continues unformatted; used once by `insert_at_caret`, and cleared
    /// whenever the selection changes any other way. Not part of `Snap`.
    pub pending_marks: Option<Marks>,
    /// Bumped by every change to `doc` (each edit, undo and redo, and
    /// `touch`), so a caller can tell cheaply whether it changed since it
    /// last looked. Unique across cores: a new core never repeats one.
    revision: u64,
    /// An undo group is open (`begin_group`): edits inside it add no undo
    /// steps of their own. Holds the revision right after its snapshot,
    /// so an empty group leaves no step behind.
    group: Option<(u64, Vec<Arc<Snap>>)>,
    /// Table cells selected as a rectangle (`cells`); `sel` is then the
    /// caret in its moving corner. Cleared by any other selection.
    pub cells: Option<CellSel>,
    /// The most undo and redo may keep, in bytes (`UNDO_BYTES`).
    undo_limit: usize,
}

/// Undo and redo keep at most about this much of a note...
pub const UNDO_BYTES: usize = 64 * 1024 * 1024;
/// ...but always the last this many steps, whatever their size.
pub const UNDO_KEEP: usize = 100;

/// Block `id`, if it's still being recorded (no file yet), becomes `kind`,
/// called `name` (words already in it stay).
pub fn end_recording(blocks: &mut [Block], id: BlockId, kind: &BlockKind, name: &str) -> bool {
    match blocks.iter_mut().find(|b| b.id == id && b.kind.is_recording()) {
        Some(b) => {
            b.kind = kind.clone();
            if b.text.is_empty() && matches!(kind, BlockKind::Audio { .. }) {
                b.text = crate::RichText::plain(crate::clean_clip_name(name));
            }
            true
        }
        None => false,
    }
}

/// Revisions come from one counter, so two cores never share one.
static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_revision() -> u64 {
    REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone)]
struct Snap {
    doc: Document,
    sel: Option<Sel>,
    /// About what it takes in memory (`doc_bytes`), counted when made.
    bytes: usize,
}

impl Snap {
    fn new(doc: Document, sel: Option<Sel>) -> Arc<Snap> {
        let bytes = doc_bytes(&doc);
        Arc::new(Snap { doc, sel, bytes })
    }
}

impl Core {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            sel: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            pending_marks: None,
            revision: next_revision(),
            group: None,
            cells: None,
            undo_limit: UNDO_BYTES,
        }
        .with_cell_ids()
    }

    fn with_cell_ids(mut self) -> Self {
        self.ensure_cell_ids();
        self
    }

    /// See `revision`: it changes whenever `doc` does.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `doc` was changed directly (not through an edit): a new revision.
    pub fn touch(&mut self) {
        self.revision = next_revision();
    }

    pub fn empty() -> Self {
        Self::new(Document::default())
    }

    /// Snapshot before mutating. Callers that produce a noop must return
    /// early *before* calling this so undo doesn't accrue dead entries.
    pub fn checkpoint(&mut self) {
        if self.group.is_some() {
            self.touch();
            return;
        }
        self.undo.push(Snap::new(self.doc.clone(), self.sel));
        self.redo.clear();
        self.trim_undo();
        self.touch();
    }

    /// The oldest undo steps go while undo and redo (an open group's
    /// redo too) keep more than `undo_limit`, the last `UNDO_KEEP` always
    /// staying. An open group's step is the newest, so it's never cut.
    fn trim_undo(&mut self) {
        let kept = self.group.iter().flat_map(|(_, r)| r.iter());
        let mut total: usize = self.undo.iter().chain(&self.redo).chain(kept).map(|s| s.bytes).sum();
        let mut cut = 0;
        while total > self.undo_limit && self.undo.len() - cut > UNDO_KEEP {
            total -= self.undo[cut].bytes;
            cut += 1;
        }
        self.undo.drain(..cut);
    }

    /// The recording into block `id` has ended: the block is `kind` from
    /// here on, in every undo and redo step too, so no step brings back
    /// one that's still recording. No undo step of its own. Whether
    /// anything here had it.
    pub fn end_recording(&mut self, id: BlockId, kind: &BlockKind, name: &str) -> bool {
        let mut had = end_recording(&mut self.doc.blocks, id, kind, name);
        let kept = self.group.iter_mut().flat_map(|(_, redo)| redo.iter_mut());
        for s in self.undo.iter_mut().chain(&mut self.redo).chain(kept) {
            // Copied (if shared) only when it has the recording.
            if s.doc.blocks.iter().any(|b| b.id == id && b.kind.is_recording()) {
                had |= end_recording(&mut Arc::make_mut(s).doc.blocks, id, kind, name);
            }
        }
        if had {
            self.touch();
        }
        had
    }

    /// Record Again ended: recording block `id` plays `kind`'s take from
    /// here on, its name as it was, as one undo step (undo brings the old
    /// take back). Whether it's there.
    pub fn retake(&mut self, id: BlockId, kind: &BlockKind) -> bool {
        let at = self.doc.blocks.iter().position(|b| b.id == id && matches!(b.kind, BlockKind::Audio { .. }) && !b.kind.is_recording());
        let Some(i) = at.filter(|_| matches!(kind, BlockKind::Audio { .. }) && self.doc.blocks.iter().all(|b| b.id != id || b.kind != *kind)) else {
            return false;
        };
        self.checkpoint();
        self.doc.blocks[i].kind = kind.clone();
        true
    }

    /// Record Again cut off (a quit, or a crash found at launch): its
    /// take goes into a new recording block named `name` right after
    /// recording `id`, which keeps its own: `take`, made once so every
    /// view has the same block. An undo step. Whether it went in (`id`
    /// there, `take`'s id unused).
    pub fn add_take_below(&mut self, id: BlockId, take: &Block) -> bool {
        let at = self.doc.blocks.iter().position(|b| b.id == id && matches!(b.kind, BlockKind::Audio { .. }) && !b.kind.is_recording());
        let ok = matches!(take.kind, BlockKind::Audio { .. }) && !take.kind.is_recording() && !self.doc.blocks.iter().any(|b| has_id(b, take.id));
        let Some(i) = at.filter(|_| ok) else {
            return false;
        };
        self.checkpoint();
        self.doc.blocks.insert(i + 1, take.clone());
        true
    }

    /// `add_take_below` when that recording is gone: at the note's end.
    pub fn add_take_at_end(&mut self, take: &Block) -> bool {
        if !matches!(take.kind, BlockKind::Audio { .. }) || take.kind.is_recording() || self.doc.blocks.iter().any(|b| has_id(b, take.id)) {
            return false;
        }
        self.checkpoint();
        self.doc.blocks.push(take.clone());
        true
    }

    /// Start an undo group: one snapshot now, and every edit until
    /// `end_group` undoes with it as one step (Vim's Insert session). A
    /// group already open goes on.
    pub fn begin_group(&mut self) {
        if self.group.is_some() {
            return;
        }
        self.reset_coalesce();
        // The redo steps go only if something changes in the group.
        let redo = std::mem::take(&mut self.redo);
        self.checkpoint();
        self.group = Some((self.revision, redo));
        // The redo steps it keeps count too.
        self.trim_undo();
    }

    /// End the undo group; if nothing changed in it, its snapshot goes.
    pub fn end_group(&mut self) {
        let Some((at, redo)) = self.group.take() else { return };
        if self.revision == at {
            self.undo.pop();
            self.redo = redo;
        }
        self.reset_coalesce();
    }

    pub fn in_group(&self) -> bool {
        self.group.is_some()
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }

    /// The same note open in another view was edited there: take its
    /// body, undo steps and revision (so undo follows the body, and the
    /// edit isn't saved twice), and keep this view's own selection,
    /// clamped to the new text. What's typed next here is a step of its
    /// own.
    pub fn adopt(&mut self, other: &Core) {
        let mine = self.sel.map(|s| (s, self.block_index(s.anchor.block), self.block_index(s.caret.block)));
        *self = other.clone();
        self.last_edit = None;
        self.pending_marks = None;
        self.cells = None;
        self.group = None;
        self.sel = mine.and_then(|(s, ai, ci)| {
            Some(Sel { anchor: self.clamped(s.anchor, ai)?, caret: self.clamped(s.caret, ci)? })
        });
    }

    /// `p` in this doc: its offset within its block's text, on a char
    /// boundary; a block that's gone gives way to the one now at its old
    /// index `was` (or the last).
    fn clamped(&self, p: Pos, was: Option<usize>) -> Option<Pos> {
        let block = match self.block_index(p.block) {
            Some(i) => &self.doc.blocks[i],
            None => {
                let i = was.unwrap_or(usize::MAX).min(self.doc.blocks.len().checked_sub(1)?);
                &self.doc.blocks[i]
            }
        };
        let text = &block.text.text;
        let mut offset = if block.id == p.block { p.offset.min(text.len()) } else { text.len() };
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        Some(Pos { block: block.id, offset })
    }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn undo(&mut self) -> bool {
        self.end_group();
        let Some(prev) = self.undo.pop() else { return false };
        let prev = Arc::unwrap_or_clone(prev);
        self.redo.push(Snap::new(std::mem::replace(&mut self.doc, prev.doc), self.sel));
        self.cells = None;
        self.touch();
        self.sel = prev.sel;
        self.last_edit = None;
        self.pending_marks = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end_group();
        let Some(next) = self.redo.pop() else { return false };
        let next = Arc::unwrap_or_clone(next);
        self.undo.push(Snap::new(std::mem::replace(&mut self.doc, next.doc), self.sel));
        self.cells = None;
        self.touch();
        self.sel = next.sel;
        self.last_edit = None;
        self.pending_marks = None;
        true
    }

    /// `doc` from outside the keyboard (the AI's edit) as one undo step:
    /// ⌘Z gives back the exact blocks and ids it replaced. The caret stays
    /// in its block (clamped to its text), or goes to the block now at its
    /// place. False, and no step, when `doc` is what's there.
    pub fn set_doc_as_edit(&mut self, doc: Document) -> bool {
        if doc == self.doc {
            return false;
        }
        self.end_group();
        self.reset_coalesce();
        self.checkpoint();
        let at = self.sel.and_then(|s| self.block_index(s.caret.block));
        self.doc = doc;
        self.ensure_cell_ids();
        self.cells = None;
        self.pending_marks = None;
        self.sel = self.sel.and_then(|s| self.kept(s)).or_else(|| {
            let b = at.and_then(|i| self.doc.blocks.get(i)).or(self.doc.blocks.last())?;
            Some(Sel::caret(Pos { block: b.id, offset: 0 }))
        });
        true
    }

    /// `sel`, if its blocks are still here, offsets clamped to their text.
    fn kept(&self, sel: Sel) -> Option<Sel> {
        let fix = |p: Pos| {
            let t = &self.text_of(p.block)?.text;
            Some(Pos { block: p.block, offset: t.floor_char_boundary(p.offset.min(t.len())) })
        };
        Some(Sel { anchor: fix(sel.anchor)?, caret: fix(sel.caret)? })
    }

    /// True if the last edit was `kind` on `block` recently enough to collapse.
    pub(crate) fn coalescing(&self, kind: EditKind, block: BlockId) -> bool {
        let Some(last) = self.last_edit else { return false };
        last.kind == kind
            && last.block == block
            && last.at.elapsed().as_millis() < COALESCE_MS
    }

    pub(crate) fn mark_edit(&mut self, kind: EditKind, block: BlockId) {
        self.last_edit = Some(LastEdit { kind, block, at: Instant::now() });
        self.touch();
    }

    /// The next edit starts an undo step of its own (it isn't joined to
    /// the typing before it): a dictation is one step.
    pub fn reset_coalesce(&mut self) {
        self.last_edit = None;
    }

    /// Allocate a new `BlockId`, unused in this note. Random (63 bits, so
    /// it fits SQLite's INTEGER), not counted up: two devices adding a
    /// block to the same note while apart don't make the same id. Does
    /// not checkpoint.
    pub fn fresh_id(&mut self) -> BlockId {
        #[cfg(test)]
        SCANS.with(|s| s.set(s.get() + 1));
        loop {
            let id = BlockId(crate::block::random_block_id());
            if !self.doc.blocks.iter().any(|b| has_id(b, id)) {
                return id;
            }
        }
    }

    /// Tests only: undo's limit, in bytes.
    #[cfg(test)]
    pub(crate) fn set_undo_limit(&mut self, bytes: usize) {
        self.undo_limit = bytes;
    }

    /// Tests only: the undo steps kept.
    #[cfg(test)]
    pub(crate) fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    /// Tests only: the bytes undo and redo keep (an open group's redo too).
    #[cfg(test)]
    pub(crate) fn undo_bytes(&self) -> usize {
        let kept = self.group.iter().flat_map(|(_, r)| r.iter());
        self.undo.iter().chain(&self.redo).chain(kept).map(|s| s.bytes).sum()
    }

    /// Tests only: every undo step is the one `other` has, not a copy.
    #[cfg(test)]
    pub(crate) fn shares_undo_with(&self, other: &Core) -> bool {
        self.undo.len() == other.undo.len()
            && self.undo.iter().zip(&other.undo).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// `n` new block ids, none of them in the note or twice: the note
    /// looked through once (`fresh_id` looks through it for each).
    pub(crate) fn fresh_ids(&mut self, n: usize) -> Vec<BlockId> {
        #[cfg(test)]
        SCANS.with(|s| s.set(s.get() + 1));
        fn all(bs: &[crate::Block], seen: &mut std::collections::HashSet<BlockId>) {
            for b in bs {
                seen.insert(b.id);
                all(&b.children, seen);
            }
        }
        let mut seen = std::collections::HashSet::new();
        all(&self.doc.blocks, &mut seen);
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let id = BlockId(crate::block::random_block_id());
            if seen.insert(id) {
                out.push(id);
            }
        }
        out
    }

    pub(crate) fn block_index(&self, id: BlockId) -> Option<usize> {
        #[cfg(test)]
        SCANS.with(|s| s.set(s.get() + 1));
        self.doc.blocks.iter().position(|b| b.id == id)
    }

    /// Document-order compare: earlier block comes first; then offset.
    pub(crate) fn pos_cmp(&self, a: Pos, b: Pos) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self.order_key(a), self.order_key(b)) {
            (Some(ka), Some(kb)) => ka.cmp(&kb),
            _ => Ordering::Equal,
        }
    }

    /// `(start, end)` of a selection in document order.
    pub fn ordered(&self, sel: Sel) -> (Pos, Pos) {
        if self.pos_cmp(sel.anchor, sel.caret).is_le() {
            (sel.anchor, sel.caret)
        } else {
            (sel.caret, sel.anchor)
        }
    }

    /// Plain text content of the selection, concatenating across blocks
    /// with `\n` between them.
    pub fn selected_text(&self, sel: Sel) -> String {
        self.selected_parts(sel).iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// The selection, one part per block with its marks (links among
    /// them): what [`Self::selected_text`] joins. For the AI, which must
    /// see a link to a locked note as "locked note", not its words.
    pub fn selected_parts(&self, sel: Sel) -> Vec<crate::RichText> {
        self.selected_ranges(sel).into_iter().map(|(t, r)| t.slice(r)).collect()
    }

    /// The selection as each block's whole text and the part of it
    /// selected (a picture or recording: its source, whole): for the AI,
    /// which hides a link only partly selected too.
    pub fn selected_ranges(&self, sel: Sel) -> Vec<(crate::RichText, std::ops::Range<usize>)> {
        if sel.is_collapsed() {
            return Vec::new();
        }
        let (start, end) = self.ordered(sel);
        // In one cell: its text.
        if start.block == end.block
            && self.block_index(start.block).is_none()
            && let Some(t) = self.text_of(start.block)
        {
            return vec![if t.text.get(start.offset..end.offset).is_some() { (t.clone(), start.offset..end.offset) } else { (crate::RichText::default(), 0..0) }];
        }
        let Some(si) = self.block_index(start.block) else { return Vec::new() };
        let Some(ei) = self.block_index(end.block) else { return Vec::new() };
        if si == ei {
            return vec![(self.doc.blocks[si].text.clone(), start.offset..end.offset)];
        }
        // A picture copies as its Markdown, `![alt](src)`; a recording as
        // its name, whole.
        let part = |i: usize, r: std::ops::Range<usize>| -> (crate::RichText, std::ops::Range<usize>) {
            let b = &self.doc.blocks[i];
            let whole = |t: crate::RichText| {
                let n = t.text.len();
                (t, 0..n)
            };
            match &b.kind {
                crate::BlockKind::Image { .. } => whole(crate::RichText::plain(block_source(b).unwrap_or_default())),
                crate::BlockKind::Audio { .. } => whole(crate::RichText::plain(b.text.text.clone())),
                _ => (b.text.clone(), r),
            }
        };
        let mut out = vec![part(si, start.offset..self.doc.blocks[si].text.text.len())];
        out.extend((si + 1..ei).map(|i| part(i, 0..self.doc.blocks[i].text.text.len())));
        out.push(part(ei, 0..end.offset));
        out
    }

    /// The selection as blocks, for Markdown (`to_markdown`): whole blocks
    /// keep their kind and what's under them; a block cut at an end keeps
    /// its kind and the marks of the part that's in. In one cell: that
    /// text, as a paragraph; across cells, or from a cell out, the table
    /// whole. Empty when nothing is selected.
    pub fn selected_blocks(&self, sel: Sel) -> Vec<Block> {
        if sel.is_collapsed() {
            return Vec::new();
        }
        let (start, end) = self.ordered(sel);
        if start.block == end.block
            && self.block_index(start.block).is_none()
            && let Some(t) = self.text_of(start.block)
        {
            let mut b = Block::new(crate::BlockId(crate::block::random_block_id()), crate::BlockKind::Text);
            b.text = t.slice(start.offset.min(t.text.len())..end.offset.min(t.text.len()));
            return vec![b];
        }
        // An end in a table's cell: the table, whole.
        let top = |id| self.block_index(id).or_else(|| self.cell_at(id).map(|c| c.table));
        let (Some(si), Some(ei)) = (top(start.block), top(end.block)) else { return Vec::new() };
        let mut out = Vec::new();
        for (i, b) in self.doc.blocks.iter().enumerate().take(ei + 1).skip(si) {
            let mut b = b.clone();
            let len = b.text.text.len();
            let from = if i == si { start.offset.min(len) } else { 0 };
            let to = if i == ei { end.offset.min(len) } else { len };
            // A picture or a recording is whole or not at all.
            let solid = matches!(b.kind, crate::BlockKind::Image { .. } | crate::BlockKind::Audio { .. } | crate::BlockKind::Table(_));
            if !solid && (from, to) != (0, len) {
                b.text = b.text.slice(from..to);
                b.children.clear();
            }
            // Begun at the end of a block of words, or ended at the start
            // of one: none of it is in.
            if si != ei && !solid && len > 0 && ((i == si && from == len) || (i == ei && to == 0)) {
                continue;
            }
            out.push(b);
        }
        out
    }

    /// What ⌘C copies with the caret on a picture: `![alt](src)`. `None`
    /// when the caret isn't on one.
    pub fn caret_block_source(&self) -> Option<String> {
        let sel = self.sel?;
        let i = self.block_index(sel.caret.block)?;
        block_source(&self.doc.blocks[i])
    }
}

/// A picture block as Markdown, `![alt](src)`.
fn block_source(b: &crate::Block) -> Option<String> {
    match &b.kind {
        crate::BlockKind::Image { src, alt, .. } => Some(format!("![{}]({src})", alt.as_deref().unwrap_or(""))),
        _ => None,
    }
}

/// About how much memory a copy of `doc` takes: its blocks, their text
/// and runs, and what's under them. Counted once, when a step is made.
fn doc_bytes(doc: &Document) -> usize {
    fn blocks(bs: &[Block]) -> usize {
        bs.iter()
            .map(|b| std::mem::size_of::<Block>() + b.text.text.len() + b.text.runs.len() * std::mem::size_of::<crate::text::Run>() + blocks(&b.children))
            .sum()
    }
    std::mem::size_of::<Document>() + doc.title.text.len() + blocks(&doc.blocks)
}

// Tests only: how many times the note's blocks were looked through, to
// count a paste's work without timing it.
#[cfg(test)]
thread_local! {
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn has_id(b: &crate::Block, id: BlockId) -> bool {
    b.id == id || b.children.iter().any(|c| has_id(c, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BlockKind;

    #[test]
    fn append_then_undo_redo() {
        let mut c = Core::empty();
        assert!(c.doc.blocks.is_empty());
        let id = c.append_block(BlockKind::Text);
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].id, id);
        assert!(c.undo());
        assert!(c.doc.blocks.is_empty());
        assert!(c.redo());
        assert_eq!(c.doc.blocks.len(), 1);
    }

    #[test]
    fn set_text_stacks_up() {
        let mut c = Core::empty();
        let id = c.append_block(BlockKind::Text);
        c.set_block_text(id, "hello");
        c.set_block_text(id, "world");
        assert_eq!(c.doc.blocks[0].text.text, "world");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "hello");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "");
        c.undo();
        assert!(c.doc.blocks.is_empty());
        assert!(!c.undo());
    }

    #[test]
    fn noop_set_text_doesnt_checkpoint() {
        let mut c = Core::empty();
        let id = c.append_block(BlockKind::Text);
        c.set_block_text(id, "x");
        assert!(!c.set_block_text(id, "x"));
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "");
    }

    #[test]
    fn remove_block_undoes() {
        let mut c = Core::empty();
        let a = c.append_block(BlockKind::Text);
        let _b = c.append_block(BlockKind::Text);
        c.remove_block(0);
        assert_eq!(c.doc.blocks.len(), 1);
        c.undo();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[0].id, a);
    }

    #[test]
    fn fresh_ids_are_unique_including_nested_and_fit_sqlite() {
        let mut inner = crate::Block::new(BlockId(10), BlockKind::Text);
        inner.children.push(crate::Block::new(BlockId(2), BlockKind::Text));
        let mut outer = crate::Block::new(BlockId(5), BlockKind::Quote);
        outer.children.push(inner);
        let mut doc = Document::default();
        doc.blocks.push(outer);
        let mut c = Core::new(doc);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..10_000 {
            let id = c.fresh_id();
            assert!(![2, 5, 10].contains(&id.0));
            assert!(id.0 > 0 && id.0 <= i64::MAX as u64);
            assert!(seen.insert(id), "{id:?} twice");
        }
    }

    #[test]
    fn redo_cleared_on_new_edit() {
        let mut c = Core::empty();
        c.append_block(BlockKind::Text);
        c.undo();
        assert!(c.can_redo());
        c.append_block(BlockKind::Text);
        assert!(!c.can_redo());
    }
}

#[cfg(test)]
#[path = "undo_memory_tests.rs"]
mod undo_memory_tests;
