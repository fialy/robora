//! Mutating operations on `Core`. Every public method checkpoints before
//! it mutates, so undo restores both document and caret. Ops that run on
//! a range (non-collapsed sel) delete the range first as part of the
//! same checkpoint.

use super::{Core, EditKind, PastePlace, Pos, Sel};
use crate::block::{StartBackspace, remove_atomic};
use crate::{Block, BlockId, BlockKind, RichText};
use crate::text::Marks;

/// Whether parsed Markdown has structure a line of words wouldn't: a
/// block that isn't a plain paragraph, or nesting. Pasted into a block
/// with text, only such Markdown keeps its blocks; otherwise the lines
/// take inline rules alone, so `# 1` typed mid-sentence stays words.
fn has_structure(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| b.kind != BlockKind::Text || b.depth > 0 || !b.children.is_empty())
}

/// The paste's blocks as Markdown, a paragraph's lines each a paragraph
/// of their own (the reader keeps a soft break as a line break, as a
/// note file means it; a pasted answer means a line per paragraph).
fn paste_blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for b in crate::format::markdown::from_markdown(text) {
        if b.kind != BlockKind::Text || !b.text.text.contains('\n') {
            out.push(b);
            continue;
        }
        let mut start = 0;
        let ends = b.text.text.match_indices('\n').map(|(i, _)| i).chain([b.text.len()]).collect::<Vec<_>>();
        for (n, end) in ends.into_iter().enumerate() {
            let mut line = b.clone();
            line.text = b.text.slice(start..end);
            if n > 0 {
                line.children.clear();
            }
            start = end + 1;
            if !line.text.text.trim().is_empty() {
                out.push(line);
            }
        }
    }
    out
}

/// One line with its inline Markdown read as marks (`**x**`, `` `x` ``,
/// links). A line that reads as more than inline text (`# 1`, `- x`)
/// stays as written.
fn inline_line(line: &str) -> RichText {
    match crate::format::markdown::read_inline(line) {
        crate::format::markdown::InlineRead::Marks(rt) => rt,
        _ => RichText::plain(line),
    }
}

/// The kind a block split from one of `kind` takes: a list goes on as the
/// list, anything else as a paragraph (as Enter does).
fn continued_kind(kind: &BlockKind) -> BlockKind {
    match kind {
        BlockKind::Bullet => BlockKind::Bullet,
        BlockKind::Ordered => BlockKind::Ordered,
        BlockKind::Todo { .. } => BlockKind::Todo { done: false },
        _ => BlockKind::Text,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineMark {
    Bold,
    Italic,
    Code,
    Strike,
}

impl Core {
    pub fn append_block(&mut self, kind: BlockKind) -> BlockId {
        self.reset_coalesce();
        self.checkpoint();
        let id = self.fresh_id();
        self.doc.blocks.push(Block::new(id, kind));
        self.ensure_cell_ids();
        id
    }

    pub fn insert_block(&mut self, at: usize, kind: BlockKind) -> BlockId {
        self.reset_coalesce();
        self.checkpoint();
        let id = self.fresh_id();
        self.doc.blocks.insert(at, Block::new(id, kind));
        self.ensure_cell_ids();
        id
    }

    pub fn remove_block(&mut self, at: usize) -> Option<Block> {
        if at >= self.doc.blocks.len() {
            return None;
        }
        self.reset_coalesce();
        self.checkpoint();
        Some(self.doc.blocks.remove(at))
    }

    /// Replace a block's plain text. Noop (no checkpoint, returns false) if
    /// the id is missing or the text is unchanged.
    pub fn set_block_text(&mut self, id: BlockId, text: &str) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        if self.doc.blocks[idx].text.text == text {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        self.doc.blocks[idx].text = RichText::plain(text);
        true
    }

    /// Delete the current selection if any. Caret lands at the range start.
    /// Noop on a collapsed sel.
    pub fn delete_selection(&mut self) -> bool {
        if self.cells.is_some() {
            self.cells_clear();
            return true;
        }
        self.pending_marks = None;
        let Some(sel) = self.sel else { return false };
        if sel.is_collapsed() {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        let start = self.apply_delete_range(sel);
        self.sel = Some(Sel::caret(start));
        true
    }

    /// Insert `text` at the caret. Non-collapsed sel is replaced.
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() || self.cell_insert(text) {
            return;
        }
        let had_range = self.sel.map(|s| !s.is_collapsed()).unwrap_or(false);
        if had_range {
            self.reset_coalesce();
            self.checkpoint();
            let start = self.apply_delete_range(self.sel.unwrap());
            self.sel = Some(Sel::caret(start));
            self.insert_at_caret(text);
            // Mark for coalescing so follow-on typing joins this entry.
            self.mark_edit(EditKind::Insert, start.block);
            return;
        }
        // Collapsed-sel path: coalesce consecutive inserts on the same block.
        let needs_new_block = self
            .sel
            .map(|s| self.block_index(s.caret.block).is_none())
            .unwrap_or(true);
        let coalesce = !needs_new_block
            && self
                .sel
                .map(|s| self.coalescing(EditKind::Insert, s.caret.block))
                .unwrap_or(false);
        if !coalesce {
            self.checkpoint();
        }
        if needs_new_block {
            let id = self.fresh_id();
            self.doc.blocks.push(Block::new(id, BlockKind::Text));
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
        // Typing on a divider or a picture starts a paragraph after it.
        if let Some(idx) = self.sel.and_then(|s| self.block_index(s.caret.block))
            && self.doc.blocks[idx].kind.is_atomic()
        {
            let id = self.fresh_id();
            let mut b = Block::new(id, BlockKind::Text);
            b.depth = self.doc.blocks[idx].depth;
            self.doc.blocks.insert(idx + 1, b);
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        }
        self.insert_at_caret(text);
        let block = self.sel.unwrap().caret.block;
        self.mark_edit(EditKind::Insert, block);
        // Block-level markdown shortcuts: typing `# `, `- `, `> `, `[] `,
        // etc. at the start of a Text block flips the block kind in place.
        self.try_markdown_shortcut();
        // Inline shortcuts: `**bold**`, `*italic*`, `` `code` ``, `~~strike~~`
        // apply the appropriate mark when the closing delimiter is typed.
        self.try_inline_markdown();
    }

    /// Replace `range` of block `id` with `text` (the input method's path:
    /// an accent replacing the letter typed before it, a text replacement,
    /// a composition's update). The range is clamped to the text and to
    /// char boundaries; the new text takes the marks of what's before it
    /// (or `pending_marks`); the caret goes after it. Coalesces with typing
    /// in the block, so it undoes as typing does. No markdown shortcuts:
    /// call `after_typing` when the text is final.
    pub fn replace_in_block(&mut self, id: BlockId, range: std::ops::Range<usize>, text: &str) {
        if !self.coalescing(EditKind::Insert, id) {
            self.checkpoint();
        }
        self.replace_in_block_unchecked(id, range, text);
    }

    /// Replace `range` of block `id` with `text` as its own undo step (a
    /// spelling correction picked from a menu): never merged with typing
    /// before or after it. The caret goes after the new text.
    pub fn replace_as_step(&mut self, id: BlockId, range: std::ops::Range<usize>, text: &str) {
        if self.text_of(id).is_none() {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        self.replace_in_block_unchecked(id, range, text);
        self.reset_coalesce();
    }

    /// Replace `range` of block `id` with a note link showing `shown` (the
    /// `[[query` typed before it), as one undo step. The caret goes after
    /// the link; what's typed next isn't part of it.
    pub fn insert_link(&mut self, id: BlockId, range: std::ops::Range<usize>, shown: &str, url: &str) {
        if shown.is_empty() || self.block_index(id).is_some_and(|i| self.doc.blocks[i].kind.is_atomic()) {
            return;
        }
        if self.text_of(id).is_none() {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        self.put_link(id, range, shown, url);
    }

    /// A pasted link (`[[…]]` read by the app): `shown` linking to `url`
    /// where a plain paste would go (`paste_target`: over the selection,
    /// at the caret, in a new paragraph after a picture or at the note's
    /// end with no caret), in one undo step.
    pub fn paste_link(&mut self, shown: &str, url: &str) {
        if shown.is_empty() {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        self.paste_target();
        let Some(at) = self.sel.map(|s| s.caret) else { return };
        self.put_link(at.block, at.offset..at.offset, shown, url);
    }

    /// `shown` with the link mark over `range` of block `id`, the caret
    /// after it. No checkpoint (the caller's).
    fn put_link(&mut self, id: BlockId, range: std::ops::Range<usize>, shown: &str, url: &str) {
        let Some(rt) = self.text_mut(id) else { return };
        let end = rt.text.floor_char_boundary(range.end.min(rt.text.len()));
        let start = rt.text.floor_char_boundary(range.start.min(end));
        let base = rt.marks_at(start);
        let marks = crate::Marks { link: Some(url.to_string()), code: false, inline: None, ..base };
        let mut ins = RichText::default();
        ins.push(shown, marks);
        rt.replace(start..end, &ins);
        self.sel = Some(Sel::caret(Pos { block: id, offset: start + shown.len() }));
        self.touch();
        self.reset_coalesce();
    }

    /// Block `id`'s anchor, made if it has none (something links to it
    /// now). Not an edit: no undo step, and every undo and redo state of
    /// the block gets it too, so undoing doesn't break the link.
    pub fn anchor_block(&mut self, id: BlockId) -> Option<String> {
        let idx = self.block_index(id)?;
        let had = self.doc.blocks[idx].anchor.is_some();
        let a = crate::links::ensure_anchor(&mut self.doc.blocks, idx)?;
        if !had {
            for snap in self.undo.iter_mut().chain(self.redo.iter_mut()) {
                let taken = snap.doc.blocks.iter().any(|b| b.anchor.as_deref() == Some(a.as_str()));
                // Copied (if shared with another view) only when it changes.
                if !taken && snap.doc.blocks.iter().any(|b| b.id == id && b.anchor.is_none()) {
                    let snap = std::sync::Arc::make_mut(snap);
                    if let Some(b) = snap.doc.blocks.iter_mut().find(|b| b.id == id) {
                        b.anchor = Some(a.clone());
                    }
                }
            }
            self.touch();
        }
        Some(a)
    }

    /// `replace_as_step` for the note's title (a correction picked for a
    /// word in it): one undo step; the selection stays where it was.
    pub fn replace_in_title(&mut self, range: std::ops::Range<usize>, text: &str) {
        if self.doc.title.text.get(range.clone()).is_none() {
            return;
        }
        self.reset_coalesce();
        self.checkpoint();
        self.doc.title.replace(range, &RichText::plain(text));
        self.touch();
    }

    /// `replace_in_block` for a composition in progress: never a new undo
    /// step, so the whole composition (however long it takes) undoes as one.
    pub fn compose_in_block(&mut self, id: BlockId, range: std::ops::Range<usize>, text: &str) {
        self.replace_in_block_unchecked(id, range, text);
    }

    fn replace_in_block_unchecked(&mut self, id: BlockId, range: std::ops::Range<usize>, text: &str) {
        let Some(idx) = self.block_index(id) else {
            if self.cell_at(id).is_some() {
                self.cell_put(id, range, text);
                self.mark_edit(EditKind::Insert, id);
            }
            return;
        };
        self.touch();
        // Never text inside a divider or a picture: a paragraph after it.
        if self.doc.blocks[idx].kind.is_atomic() {
            let new = self.paragraph_after(idx);
            return self.replace_in_block_unchecked(new, 0..0, text);
        }
        let rt = &mut self.doc.blocks[idx].text;
        let s = &rt.text;
        let end = s.floor_char_boundary(range.end.min(s.len()));
        let start = s.floor_char_boundary(range.start.min(end));
        let pending = self.pending_marks.take();
        let marks = pending.clone().unwrap_or_else(|| rt.marks_at(start));
        let mut ins = RichText::default();
        ins.push(text, marks);
        rt.replace(start..end, &ins);
        self.pending_marks = sticky(pending);
        self.sel = Some(Sel::caret(Pos { block: id, offset: start + text.len() }));
        self.mark_edit(EditKind::Insert, id);
    }

    /// The markdown shortcuts `insert` runs after typing (`# `, `- `,
    /// `**bold**`, …), for text that arrived another way (a composition's
    /// commit, an accent).
    pub fn after_typing(&mut self) {
        self.try_markdown_shortcut();
        self.try_inline_markdown();
    }

    /// `after_typing` without the block shortcuts: only `**bold**` and
    /// friends, for a caller that keeps the block's kind itself (the
    /// iPhone's one-block editor).
    pub fn after_typing_inline(&mut self) {
        self.try_inline_markdown();
    }

    // ---- deleting words and lines ----

    /// ⌥⌫: back to the start of the previous word. A selection, or a
    /// caret at the block's start, does what ⌫ does.
    pub fn delete_word_back(&mut self) {
        let Some(sel) = self.sel else { return };
        if !sel.is_collapsed() || sel.caret.offset == 0 {
            return self.backspace();
        }
        let to = self.word_left(sel.caret);
        self.delete_back_to(to.offset);
    }

    /// ⌥⌦: forward to the end of the next word. A selection, or a caret
    /// at the block's end, does what ⌦ does.
    pub fn delete_word_forward(&mut self) {
        let Some(sel) = self.sel else { return };
        let len = self.text_of(sel.caret.block).map_or(0, |t| t.len());
        if !sel.is_collapsed() || sel.caret.offset >= len || self.on_atomic(sel.caret) {
            return self.delete_forward();
        }
        let to = self.word_right(sel.caret);
        let caret = sel.caret;
        if to.block != caret.block {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        if let Some(rt) = self.text_mut(caret.block) {
            rt.delete(caret.offset..to.offset);
        }
    }

    /// ⌘⌫ (with the row's start from the layout): delete from `offset` in
    /// the caret's block back to the caret, as one undo step. A selection,
    /// or a caret already at `offset`, does what ⌫ does.
    pub fn delete_back_to(&mut self, offset: usize) {
        let Some(sel) = self.sel else { return };
        if !sel.is_collapsed() || offset >= sel.caret.offset || self.on_atomic(sel.caret) {
            return self.backspace();
        }
        let caret = sel.caret;
        let Some(text) = self.text_of(caret.block) else { return };
        let from = super::sel::clamp_boundary(&text.text, offset);
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        if let Some(rt) = self.text_mut(caret.block) {
            rt.delete(from..caret.offset);
        }
        self.sel = Some(Sel::caret(Pos { block: caret.block, offset: from }));
    }

    // ---- marks ----

    /// ⌘B and friends. On a selection: remove the mark if every selected
    /// character has it, else add it to all of them, across blocks, but
    /// not in code blocks (or blocks without text): one undo step. On a
    /// caret: flip it for the text typed next (`pending_marks`).
    pub fn toggle_mark(&mut self, get: fn(&Marks) -> bool, set: fn(&mut Marks, bool)) {
        let Some(sel) = self.sel else { return };
        if self.cell_toggle_mark(get, set) {
            return;
        }
        if sel.is_collapsed() {
            let p = sel.caret;
            let mut m = self.pending_marks.clone().unwrap_or_else(|| {
                self.text_of(p.block).map(|t| t.marks_at(p.offset)).unwrap_or_default()
            });
            let v = get(&m);
            set(&mut m, !v);
            self.pending_marks = Some(m);
            return;
        }
        let targets = self.mark_targets(sel);
        if targets.is_empty() {
            return;
        }
        let all = targets.iter().all(|(i, r)| self.doc.blocks[*i].text.all_marks(r.clone(), get));
        self.reset_coalesce();
        self.checkpoint();
        for (i, r) in targets {
            self.doc.blocks[i].text.update_marks(r, |m| set(m, !all));
        }
    }

    /// Whether every character the selection covers (that marks apply to)
    /// has the mark: the format bar's button shows as on. A caret, or
    /// nothing marks apply to: false.
    pub fn has_mark(&self, get: fn(&Marks) -> bool) -> bool {
        let Some(sel) = self.sel.filter(|s| !s.is_collapsed()) else { return false };
        let targets = self.mark_targets(sel);
        !targets.is_empty() && targets.iter().all(|(i, r)| self.doc.blocks[*i].text.all_marks(r.clone(), get))
    }

    /// The format bar's link: the selection becomes a link to `url` (or
    /// stops being one, with `None`), across blocks but not in code, as
    /// one undo step. The selection stays. An empty `url` is `None`.
    pub fn set_link(&mut self, url: Option<&str>) {
        let Some(sel) = self.sel.filter(|s| !s.is_collapsed()) else { return };
        let url = url.map(str::trim).filter(|u| !u.is_empty()).map(str::to_string);
        let targets = self.mark_targets(sel);
        if targets.is_empty() {
            return;
        }
        self.reset_coalesce();
        self.checkpoint();
        for (i, r) in targets {
            self.doc.blocks[i].text.update_marks(r, |m| m.link = url.clone());
        }
        self.touch();
        self.reset_coalesce();
    }

    /// The part of each block a selection covers that marks apply to: not
    /// code blocks or blocks without text of their own; no empty ranges.
    fn mark_targets(&self, sel: Sel) -> Vec<(usize, std::ops::Range<usize>)> {
        let (start, end) = self.ordered(sel);
        let (Some(si), Some(ei)) = (self.block_index(start.block), self.block_index(end.block)) else {
            return vec![];
        };
        (si..=ei)
            .filter(|&i| takes_marks(&self.doc.blocks[i].kind))
            .map(|i| {
                let len = self.doc.blocks[i].text.len();
                let a = if i == si { start.offset } else { 0 };
                let b = if i == ei { end.offset } else { len };
                (i, a.min(len)..b.min(len))
            })
            .filter(|(_, r)| r.start < r.end)
            .collect()
    }

    // ---- block kinds ----

    /// ⌘⌥0 / ⌘⌥1–3 / ⌘⇧7 / ⌘⇧8: turn every text block the selection
    /// touches into `kind`, keeping its text. One undo step; nothing if
    /// none would change.
    pub fn set_kind(&mut self, kind: BlockKind) {
        let idx = self.text_blocks_in_sel();
        if idx.iter().all(|&i| self.doc.blocks[i].kind == kind) {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        for i in idx {
            self.doc.blocks[i].kind = kind.clone();
        }
    }

    /// ⌘↩: tick or untick the todo(s) the selection touches; other blocks
    /// become unticked todos. Ticks follow the first block: all ticked if
    /// it wasn't.
    pub fn toggle_todo(&mut self) {
        // ⌘Enter in code leaves the block, for a paragraph after it.
        if let Some(sel) = self.sel
            && sel.anchor.block == sel.caret.block
            && let Some(idx) = self.block_index(sel.caret.block)
            && matches!(self.doc.blocks[idx].kind, BlockKind::Code { .. })
        {
            self.pending_marks = None;
            self.reset_coalesce();
            self.checkpoint();
            self.paragraph_after(idx);
            return;
        }
        let idx = self.text_blocks_in_sel();
        let Some(&first) = idx.first() else { return };
        let done = match self.doc.blocks[first].kind {
            BlockKind::Todo { done } => !done,
            _ => false,
        };
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        for i in idx {
            self.doc.blocks[i].kind = BlockKind::Todo { done };
        }
    }

    /// A code block's language (`None` or blank: none), as one undo step.
    /// The caret stays.
    pub fn set_code_lang(&mut self, id: BlockId, lang: Option<&str>) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let BlockKind::Code { lang: cur } = &self.doc.blocks[idx].kind else { return false };
        let lang = lang.map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
        if *cur == lang {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        self.doc.blocks[idx].kind = BlockKind::Code { lang };
        true
    }

    /// Tick or untick the to-do `id` (its checkbox clicked), as one undo
    /// step. The caret and selection stay where they are.
    pub fn toggle_todo_at(&mut self, id: BlockId) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let BlockKind::Todo { done } = self.doc.blocks[idx].kind else { return false };
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        self.doc.blocks[idx].kind = BlockKind::Todo { done: !done };
        true
    }

    /// Indices of the blocks the selection touches whose kind is a kind of
    /// text (so not tables, images, files, audio or columns).
    fn text_blocks_in_sel(&self) -> Vec<usize> {
        let Some(sel) = self.sel else { return vec![] };
        let (start, end) = self.ordered(sel);
        let (Some(si), Some(ei)) = (self.block_index(start.block), self.block_index(end.block)) else {
            return vec![];
        };
        (si..=ei).filter(|&i| is_text_kind(&self.doc.blocks[i].kind)).collect()
    }

    /// Remove the divider or picture at `idx` (one undo step). The caret goes to the
    /// end of the block before it (`back`) or the start of the one after,
    /// whichever there is; a note never ends up with no blocks.
    fn remove_divider(&mut self, idx: usize, back: bool) {
        // No key ends a recording that runs; deleting it selected does.
        if !self.doc.blocks[idx].kind.is_recording() {
            self.remove_solid(idx, back);
        }
    }

    /// Delete the recording `id`, also one that runs (its menu's Delete).
    /// One undo step. Words hidden in it stay, as a paragraph.
    pub fn remove_clip(&mut self, id: BlockId) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let clip = matches!(self.doc.blocks[idx].kind, BlockKind::Audio { .. });
        if clip {
            self.remove_solid(idx, false);
        }
        clip
    }

    /// The recording `id` is called `name` (`clean_clip_name`); empty, it
    /// has no name of its own. Words hidden in it go into a paragraph
    /// under it. One undo step. Nothing happens if it isn't a recording
    /// that's finished, or if that's its name.
    pub fn rename_clip(&mut self, id: BlockId, name: &str) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let b = &self.doc.blocks[idx];
        let name = crate::clean_clip_name(name);
        if !matches!(b.kind, BlockKind::Audio { .. }) || b.kind.is_recording() || b.text == RichText::plain(name.as_str()) {
            return false;
        }
        self.reset_coalesce();
        self.checkpoint();
        let hidden = self.doc.blocks[idx].hidden_words();
        let text = std::mem::replace(&mut self.doc.blocks[idx].text, RichText::plain(name));
        if hidden {
            let below = Block { text, depth: self.doc.blocks[idx].depth, ..Block::new(self.fresh_id(), BlockKind::Text) };
            self.doc.blocks.insert(idx + 1, below);
        }
        true
    }

    fn remove_solid(&mut self, idx: usize, back: bool) {
        self.reset_coalesce();
        self.checkpoint();
        if self.doc.blocks[idx].hidden_words() {
            remove_atomic(&mut self.doc.blocks, idx);
            self.sel = Some(Sel::caret(Pos { block: self.doc.blocks[idx].id, offset: 0 }));
            return;
        }
        self.doc.blocks.remove(idx);
        if self.doc.blocks.is_empty() {
            let id = self.fresh_id();
            self.doc.blocks.push(Block::new(id, BlockKind::Text));
        }
        let to = if back && idx > 0 {
            let b = &self.doc.blocks[idx - 1];
            Pos { block: b.id, offset: b.text.len() }
        } else {
            let b = &self.doc.blocks[idx.min(self.doc.blocks.len() - 1)];
            Pos { block: b.id, offset: 0 }
        };
        self.sel = Some(Sel::caret(to));
    }

    /// Called after `insert()` with the just-typed text ending in `*`,
    /// `` ` ``, `~` or `_`. Looks for a matching opener earlier in the
    /// block and, if found, strips both delimiters and applies the mark
    /// to the content between them.
    ///
    /// Covers:
    /// - `**bold**` / `__bold__`
    /// - `*italic*` / `_italic_`
    /// - `` `code` ``
    /// - `~~strike~~`
    fn try_inline_markdown(&mut self) -> bool {
        let changed = self.try_inline_markdown_inner();
        if changed {
            self.touch();
        }
        changed
    }

    fn try_inline_markdown_inner(&mut self) -> bool {
        let Some(sel) = self.sel else { return false };
        if !sel.is_collapsed() {
            return false;
        }
        let caret = sel.caret;
        let Some(idx) = self.block_index(caret.block) else { return false };
        // Inline shortcuts don't apply inside Code blocks.
        if matches!(self.doc.blocks[idx].kind, BlockKind::Code { .. }) {
            return false;
        }
        let text = &self.doc.blocks[idx].text.text;
        if caret.offset == 0 || caret.offset > text.len() {
            return false;
        }
        let before = &text.as_bytes()[..caret.offset];

        // Check candidates in longest-delimiter-first order so `**` beats `*`.
        let candidates: &[(&[u8], &[u8], InlineMark)] = &[
            (b"**", b"**", InlineMark::Bold),
            (b"__", b"__", InlineMark::Bold),
            (b"~~", b"~~", InlineMark::Strike),
            (b"*", b"*", InlineMark::Italic),
            (b"_", b"_", InlineMark::Italic),
            (b"`", b"`", InlineMark::Code),
        ];
        for (open, close, mark) in candidates {
            let (ol, cl) = (open.len(), close.len());
            if before.len() < ol + cl + 1 || !before.ends_with(close) {
                continue;
            }
            // For `*` / `_`, skip if this is actually the inner half of
            // `**` / `__` — the Bold case already tried first.
            if ol == 1 {
                let c = open[0];
                let last2 = before.len() >= 2 && before[before.len() - 2] == c;
                if last2 {
                    continue;
                }
            }
            let content_end = before.len() - cl;
            // Find the matching opener: scan backward for `open` bytes that
            // are *not* adjacent to a longer delimiter of the same char.
            let mut search_end = content_end;
            while search_end >= ol {
                let start = search_end - ol;
                if &before[start..search_end] == *open {
                    // Guard: for single-char delimiters make sure this isn't
                    // the tail of a `**` / `__` sequence.
                    if ol == 1 {
                        let c = open[0];
                        let next_is_same = search_end < content_end
                            && before[search_end] == c
                            && *mark != InlineMark::Code;
                        let prev_is_same = start > 0 && before[start - 1] == c;
                        if next_is_same || prev_is_same {
                            search_end -= 1;
                            continue;
                        }
                    }
                    let content_start = search_end;
                    if content_start < content_end {
                        self.apply_inline_mark(
                            idx,
                            start,
                            content_start,
                            content_end,
                            *mark,
                        );
                        return true;
                    }
                    search_end -= 1;
                    continue;
                }
                search_end -= 1;
            }
        }
        false
    }

    fn apply_inline_mark(
        &mut self,
        idx: usize,
        open_start: usize,
        content_start: usize,
        content_end: usize,
        mark: InlineMark,
    ) {
        let open_len = content_start - open_start;
        let close_len = open_len; // same delimiter on both sides for all we handle
        let close_end = content_end + close_len;
        // Rebuild as before + content-with-mark-added + after, keeping every
        // existing run so earlier formatting in the block survives.
        let rt = &self.doc.blocks[idx].text;
        let mut out = rt.slice(0..open_start);
        let content = rt.slice(content_start..content_end);
        for (r, m) in content.spans() {
            let mut m: Marks = m.clone();
            match mark {
                InlineMark::Bold => m.bold = true,
                InlineMark::Italic => m.italic = true,
                InlineMark::Code => m.code = true,
                InlineMark::Strike => m.strike = true,
            }
            out.push(&content.text[r], m);
        }
        out.append(&rt.slice(close_end..rt.len()));
        let content_len = content.len();
        self.doc.blocks[idx].text = out;
        // Place caret right after the formatted content (delimiters are gone).
        let block_id = self.doc.blocks[idx].id;
        self.sel = Some(Sel::caret(Pos {
            block: block_id,
            offset: open_start + content_len,
        }));
        self.reset_coalesce();
        // Typing right after the converted span continues unformatted
        // (until the caret moves: any other sel change clears this).
        let mut m = self.doc.blocks[idx].text.marks_at(open_start + content_len);
        m.bold = false;
        m.italic = false;
        m.underline = false;
        m.strike = false;
        m.code = false;
        self.pending_marks = Some(m);
    }

    /// Opt+Up: swap the current block with the one above it. Caret stays
    /// pointing at the same block (now at the new index). No-op on the
    /// first block.
    pub fn move_block_up(&mut self) {
        self.pending_marks = None;
        self.reset_coalesce();
        let Some(sel) = self.sel else { return };
        let Some(idx) = self.block_index(sel.caret.block) else { return };
        if idx == 0 {
            return;
        }
        self.checkpoint();
        self.doc.blocks.swap(idx - 1, idx);
    }

    /// Opt+Down: swap with the block below. No-op on the last block.
    pub fn move_block_down(&mut self) {
        self.pending_marks = None;
        self.reset_coalesce();
        let Some(sel) = self.sel else { return };
        let Some(idx) = self.block_index(sel.caret.block) else { return };
        if idx + 1 >= self.doc.blocks.len() {
            return;
        }
        self.checkpoint();
        self.doc.blocks.swap(idx, idx + 1);
    }

    /// `ids` with what's under each (the deeper blocks after it), in the
    /// note's order: what `move_blocks` would move.
    pub fn with_what_is_under(&self, ids: &[BlockId]) -> Vec<BlockId> {
        let blocks = &self.doc.blocks;
        let mut moving = vec![false; blocks.len()];
        for id in ids {
            let Some(i) = self.block_index(*id) else { continue };
            moving[i] = true;
            for j in i + 1..blocks.len() {
                if blocks[j].depth <= blocks[i].depth {
                    break;
                }
                moving[j] = true;
            }
        }
        blocks.iter().zip(moving).filter(|(_, m)| *m).map(|(b, _)| b.id).collect()
    }

    /// Moves `ids` (in the note's order, wherever they are) to just before
    /// `before`, or to the end: one undo step, the blocks themselves kept
    /// (ids, text, depth), the caret on the first one moved. A block takes
    /// what's under it (the blocks after it that are deeper, as a list
    /// item's sub-items). Nothing happens, and no undo step is made, for a
    /// drop on its own place or onto its own sub-items, or with nothing to
    /// move. True when the order changed.
    pub fn move_blocks(&mut self, ids: &[BlockId], before: Option<BlockId>) -> bool {
        let blocks = &self.doc.blocks;
        let mut moving = vec![false; blocks.len()];
        for id in ids {
            let Some(i) = self.block_index(*id) else { continue };
            moving[i] = true;
            let depth = blocks[i].depth;
            for (j, b) in blocks.iter().enumerate().skip(i + 1) {
                if b.depth <= depth {
                    break;
                }
                moving[j] = true;
            }
        }
        let Some(first) = moving.iter().position(|m| *m) else { return false };
        let at = match before {
            Some(id) => match self.block_index(id) {
                Some(i) if moving[i] => return false,
                Some(i) => i,
                None => return false,
            },
            None => blocks.len(),
        };
        let mut moved = Vec::new();
        let mut rest = Vec::new();
        // Each group (a block and what's under it) by where it starts in
        // `moved`, with its first block's depth.
        let mut groups: Vec<(usize, u8)> = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            if moving[i] {
                if i == 0 || !moving[i - 1] || groups.last().is_none_or(|g| b.depth <= g.1) {
                    groups.push((moved.len(), b.depth));
                }
                moved.push(b.clone())
            } else {
                rest.push(b.clone())
            }
        }
        // Where `before` is once the moving blocks are out.
        let at = (0..at).filter(|i| !moving[*i]).count();
        let mut next = rest;
        let first_id = blocks[first].id;
        let n = moved.len();
        next.splice(at..at, moved);
        // Depths kept, but never one with nothing above it: a group's first
        // block at most one deeper than the block above it (0 at the top),
        // what's under it shifted with it, so the group keeps its shape.
        for (k, &(start, _)) in groups.iter().enumerate() {
            let (from, to) = (at + start, at + groups.get(k + 1).map_or(n, |g| g.0));
            let most = if from == 0 { 0 } else { next[from - 1].depth.saturating_add(1) };
            let shift = next[from].depth.saturating_sub(most);
            for b in &mut next[from..to] {
                b.depth -= shift.min(b.depth);
            }
        }
        if next.iter().map(|b| (b.id, b.depth)).eq(blocks.iter().map(|b| (b.id, b.depth))) {
            return false;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        self.doc.blocks = next;
        self.sel = Some(Sel::caret(Pos { block: first_id, offset: 0 }));
        true
    }

    /// Tab: indent the current block (or every block the selection
    /// touches) one level, up to `MAX_INDENT_DEPTH`. Only applies to list
    /// kinds — indenting a Heading or Code block doesn't make sense.
    pub fn indent(&mut self) {
        self.reset_coalesce();
        let Some(sel) = self.sel else { return };
        let (start, end) = self.ordered(sel);
        let Some(si) = self.block_index(start.block) else { return };
        let Some(ei) = self.block_index(end.block) else { return };
        let targets: Vec<usize> = (si..=ei)
            .filter(|&i| {
                let b = &self.doc.blocks[i];
                matches!(
                    b.kind,
                    BlockKind::Bullet
                        | BlockKind::Ordered
                        | BlockKind::Todo { .. }
                        | BlockKind::Text
                ) && b.depth < crate::block::MAX_INDENT_DEPTH
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        self.checkpoint();
        for i in targets {
            self.doc.blocks[i].depth += 1;
        }
    }

    /// Shift+Tab: outdent (reverse of `indent`). Clamps at 0.
    pub fn outdent(&mut self) {
        self.reset_coalesce();
        let Some(sel) = self.sel else { return };
        let (start, end) = self.ordered(sel);
        let Some(si) = self.block_index(start.block) else { return };
        let Some(ei) = self.block_index(end.block) else { return };
        let targets: Vec<usize> = (si..=ei)
            .filter(|&i| self.doc.blocks[i].depth > 0)
            .collect();
        if targets.is_empty() {
            return;
        }
        self.checkpoint();
        for i in targets {
            self.doc.blocks[i].depth -= 1;
        }
    }

    /// If the caret-local block is a plain Text block whose text just
    /// completed a recognized markdown prefix, change the block kind and
    /// strip the prefix. Returns true if a transformation happened.
    ///
    /// Supported triggers (caret must sit exactly after the space):
    /// `# ` … `###### ` → Heading levels 1–6; `- ` / `* ` / `+ ` → Bullet;
    /// `1. ` / `1) ` → Ordered, numbered by its place (any other number
    /// stays typed text: "24. december");
    /// `> ` → Quote; `[] ` / `[ ] ` → open Todo; `[x] ` → done Todo, in a
    /// paragraph or as all of an empty bullet's text (so `- [ ] ` typed
    /// key by key ends as a to-do).
    fn try_markdown_shortcut(&mut self) -> bool {
        let changed = self.try_markdown_shortcut_inner();
        if changed {
            self.touch();
        }
        changed
    }

    fn try_markdown_shortcut_inner(&mut self) -> bool {
        let Some(sel) = self.sel else { return false };
        if !sel.is_collapsed() {
            return false;
        }
        let caret = sel.caret;
        let Some(idx) = self.block_index(caret.block) else { return false };
        let text = &self.doc.blocks[idx].text.text;
        let off = caret.offset;
        let todo_box = |t: &str| match t {
            "[] " | "[ ] " => Some(BlockKind::Todo { done: false }),
            "[x] " => Some(BlockKind::Todo { done: true }),
            _ => None,
        };
        // A box typed as all of an empty bullet's text: `- [ ] `.
        if matches!(self.doc.blocks[idx].kind, BlockKind::Bullet) {
            let Some(kind) = todo_box(text).filter(|_| off == text.len()) else { return false };
            let len = text.len();
            let block = &mut self.doc.blocks[idx];
            block.kind = kind;
            block.text.delete(0..len);
            self.sel = Some(Sel::caret(Pos { block: caret.block, offset: 0 }));
            self.reset_coalesce();
            return true;
        }
        if !matches!(self.doc.blocks[idx].kind, BlockKind::Text) {
            return false;
        }
        let (prefix_len, new_kind) = if text.starts_with("###### ") && off == 7 {
            (7usize, BlockKind::Heading { level: 6 })
        } else if text.starts_with("##### ") && off == 6 {
            (6, BlockKind::Heading { level: 5 })
        } else if text.starts_with("#### ") && off == 5 {
            (5, BlockKind::Heading { level: 4 })
        } else if text.starts_with("### ") && off == 4 {
            (4, BlockKind::Heading { level: 3 })
        } else if text.starts_with("## ") && off == 3 {
            (3, BlockKind::Heading { level: 2 })
        } else if text.starts_with("# ") && off == 2 {
            (2, BlockKind::Heading { level: 1 })
        } else if (text.starts_with("- ") || text.starts_with("* ") || text.starts_with("+ ")) && off == 2 {
            (2, BlockKind::Bullet)
        } else if (text.starts_with("1. ") || text.starts_with("1) ")) && off == 3 {
            (3, BlockKind::Ordered)
        } else if text.starts_with("> ") && off == 2 {
            (2, BlockKind::Quote)
        } else if let Some(kind) = text.get(..off).and_then(todo_box) {
            (off, kind)
        } else {
            return false;
        };
        let block = &mut self.doc.blocks[idx];
        block.kind = new_kind;
        // Strip just the prefix; any formatted text after it keeps its runs.
        block.text.delete(0..prefix_len);
        self.sel = Some(Sel::caret(Pos {
            block: caret.block,
            offset: 0,
        }));
        self.reset_coalesce();
        true
    }

    /// Delete one scalar before the caret, OR the whole range if any.
    /// At offset 0 of a non-first block, merge into the previous block.
    pub fn backspace(&mut self) {
        if self.cell_backspace() {
            return;
        }
        self.pending_marks = None;
        let Some(sel) = self.sel else { return };
        if !sel.is_collapsed() {
            self.reset_coalesce();
            self.checkpoint();
            let start = self.apply_delete_range(sel);
            self.sel = Some(Sel::caret(start));
            return;
        }
        let caret = sel.caret;
        let Some(idx) = self.block_index(caret.block) else { return };
        // On a divider or a picture: it goes; the caret to the end of the
        // block before.
        if self.doc.blocks[idx].kind.is_atomic() {
            self.remove_divider(idx, true);
            return;
        }
        if caret.offset == 0 {
            // At the start: the divider or picture just above goes (rather
            // than this text merging into it); a formatted block (Heading /
            // Bullet / Ordered / Todo / Quote / Code) flips back to plain
            // Text first — "undo the markdown shortcut"; a second Backspace
            // does the normal merge-into-previous (`backspace_at_start`,
            // the engine's rule too).
            let previous = idx.checked_sub(1).map(|p| &self.doc.blocks[p].kind);
            match crate::block::backspace_at_start(&self.doc.blocks[idx].kind, previous) {
                StartBackspace::RemovePrevious => {
                    self.reset_coalesce();
                    self.checkpoint();
                    remove_atomic(&mut self.doc.blocks, idx - 1);
                    return;
                }
                StartBackspace::ToText => {
                    self.reset_coalesce();
                    self.checkpoint();
                    self.doc.blocks[idx].kind = BlockKind::Text;
                    return;
                }
                StartBackspace::Nothing => return,
                StartBackspace::Join => {}
            }
            self.reset_coalesce();
            self.checkpoint();
            let prev_len = self.doc.blocks[idx - 1].text.len();
            let prev_id = self.doc.blocks[idx - 1].id;
            let removed = self.doc.blocks.remove(idx);
            self.doc.blocks[idx - 1].text.append(&removed.text);
            self.sel = Some(Sel::caret(Pos { block: prev_id, offset: prev_len }));
        } else {
            if !self.coalescing(EditKind::Backspace, caret.block) {
                self.checkpoint();
            }
            let rt = &mut self.doc.blocks[idx].text;
            let new_off = super::sel::step_back(&rt.text, caret.offset);
            rt.delete(new_off..caret.offset);
            self.sel = Some(Sel::caret(Pos { block: caret.block, offset: new_off }));
            self.mark_edit(EditKind::Backspace, caret.block);
        }
    }

    /// Delete one scalar after the caret, OR the whole range if any.
    pub fn delete_forward(&mut self) {
        if self.cell_delete_forward() {
            return;
        }
        self.pending_marks = None;
        let Some(sel) = self.sel else { return };
        if !sel.is_collapsed() {
            self.reset_coalesce();
            self.checkpoint();
            let start = self.apply_delete_range(sel);
            self.sel = Some(Sel::caret(start));
            return;
        }
        let caret = sel.caret;
        let Some(idx) = self.block_index(caret.block) else { return };
        if self.doc.blocks[idx].kind.is_atomic() {
            self.remove_divider(idx, false);
            return;
        }
        let len = self.doc.blocks[idx].text.text.len();
        if caret.offset >= len {
            if idx + 1 >= self.doc.blocks.len() {
                return;
            }
            // Just before a divider or a picture: it goes.
            if self.doc.blocks[idx + 1].kind.is_recording() {
                return;
            }
            if self.doc.blocks[idx + 1].kind.is_atomic() {
                self.reset_coalesce();
                self.checkpoint();
                remove_atomic(&mut self.doc.blocks, idx + 1);
                return;
            }
            self.reset_coalesce();
            self.checkpoint();
            let removed = self.doc.blocks.remove(idx + 1);
            self.doc.blocks[idx].text.append(&removed.text);
        } else {
            if !self.coalescing(EditKind::DeleteForward, caret.block) {
                self.checkpoint();
            }
            let rt = &mut self.doc.blocks[idx].text;
            let next = super::sel::step_forward(&rt.text, caret.offset);
            rt.delete(caret.offset..next);
            self.mark_edit(EditKind::DeleteForward, caret.block);
        }
    }

    /// Enter: split the current block at the caret. Non-collapsed sel is
    /// replaced first, as part of the same undo entry.
    ///
    /// Enter in an EMPTY Bullet/Ordered/Todo moves it up a level when
    /// it's nested, and at the top exits the list — the current block
    /// becomes a plain Text block, no new block is added. Enter in a
    /// non-empty Bullet/Ordered/Todo keeps the kind so the next line is
    /// the same list item (that's `split_at_caret`'s job).
    pub fn split(&mut self) {
        if self.cell_enter() || self.pipe_row_to_table() {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        let Some(sel) = self.sel else {
            let id = self.append_block(BlockKind::Text);
            self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
            return;
        };
        self.checkpoint();
        // Return over a selection is a new line, even when it took all
        // of an item's words: never the empty item's move up or out.
        let replaced = !sel.is_collapsed();
        if replaced {
            let start = self.apply_delete_range(sel);
            self.sel = Some(Sel::caret(start));
        }
        let caret = self.sel.unwrap().caret;
        // In code, Enter is a new line; on an empty last line it leaves
        // the block (the line goes) for a paragraph after it.
        if let Some(idx) = self.block_index(caret.block)
            && matches!(self.doc.blocks[idx].kind, BlockKind::Code { .. })
        {
            let text = &self.doc.blocks[idx].text.text;
            if text.ends_with('\n') && caret.offset == text.len() {
                let end = text.len();
                self.doc.blocks[idx].text.delete(end - 1..end);
                self.paragraph_after(idx);
            } else {
                self.insert_at_caret("\n");
                self.reset_coalesce();
            }
            return;
        }
        // `---` + Enter: a divider, and a new paragraph after it.
        if let Some(idx) = self.block_index(caret.block) {
            let b = &self.doc.blocks[idx];
            if matches!(b.kind, BlockKind::Text) && b.text.text == "---" && caret.offset == 3 {
                let depth = b.depth;
                self.doc.blocks[idx].kind = BlockKind::Divider;
                self.doc.blocks[idx].text = RichText::default();
                let id = self.fresh_id();
                let mut next = Block::new(id, BlockKind::Text);
                next.depth = depth;
                self.doc.blocks.insert(idx + 1, next);
                self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
                return;
            }
        }
        // "```" or "```rust" + Enter: the paragraph is a code block, the
        // caret in it.
        if let Some(idx) = self.block_index(caret.block) {
            let b = &mut self.doc.blocks[idx];
            if matches!(b.kind, BlockKind::Text)
                && caret.offset == b.text.len()
                && let Some(lang) = fence(&b.text.text)
            {
                b.kind = BlockKind::Code { lang };
                b.text = RichText::default();
                self.sel = Some(Sel::caret(Pos { block: caret.block, offset: 0 }));
                return;
            }
        }
        // Empty list item? Exit the list instead of splitting.
        if let Some(idx) = self.block_index(caret.block) {
            let block = &self.doc.blocks[idx];
            let is_list = matches!(
                block.kind,
                BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. }
            );
            // Nested: up one level, the same kind; at the top: out of
            // the list, a paragraph.
            if is_list && block.text.text.is_empty() && !replaced {
                if block.depth > 0 {
                    self.doc.blocks[idx].depth -= 1;
                } else {
                    self.doc.blocks[idx].kind = BlockKind::Text;
                }
                return;
            }
        }
        self.split_at_caret();
    }

    /// ⇧Enter: a line break inside the block (a `\n`, as a soft break in
    /// Obsidian), its own undo step. A heading is one line and a picture
    /// or divider has no text, so there it splits as Enter does.
    pub fn line_break(&mut self) {
        if self.cell_line_break() {
            return;
        }
        let one_line = self
            .sel
            .and_then(|s| self.block_index(s.caret.block))
            .is_none_or(|i| {
                let k = &self.doc.blocks[i].kind;
                matches!(k, BlockKind::Heading { .. }) || k.is_atomic()
            });
        if one_line {
            self.split();
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        if let Some(sel) = self.sel
            && !sel.is_collapsed()
        {
            let start = self.apply_delete_range(sel);
            self.sel = Some(Sel::caret(start));
        }
        self.insert_at_caret("\n");
        // Typing after it is a new undo step, not part of the break.
        self.reset_coalesce();
    }

    /// Paste `text` as Markdown. One checkpoint; replaces the selection
    /// first if any.
    ///
    /// - In a code block: the text as it is, newlines and all.
    /// - Into an empty block: the whole paste through the block reader
    ///   (`from_markdown`): headings, lists, quotes, code, tables, marks.
    /// - Into a block with text: Markdown of more than one line with
    ///   structure in it (a list, a heading…) keeps its blocks, split
    ///   around the caret; anything else takes inline rules only, one
    ///   paragraph per line.
    ///
    /// A blank line only sets paragraphs apart; it never becomes an empty
    /// block. `paste_plain` (⌘⇧V) is the literal paste.
    pub fn paste(&mut self, text: &str) {
        self.pending_marks = None;
        if text.is_empty() {
            return;
        }
        if self.caret_cell().is_some() {
            self.paste_in_cell(text);
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.reset_coalesce();
        self.checkpoint();
        self.paste_target();
        let idx = self.sel.and_then(|s| self.block_index(s.caret.block)).expect("paste_target made one");
        let block = &self.doc.blocks[idx];
        if matches!(block.kind, BlockKind::Code { .. }) {
            self.insert_at_caret(&text);
            self.reset_coalesce();
            return;
        }
        let blocks = if block.text.is_empty() {
            paste_blocks(&text)
        } else {
            let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
            let parsed = if lines > 1 { paste_blocks(&text) } else { Vec::new() };
            if has_structure(&parsed) {
                parsed
            } else {
                // Inline rules only. Lines after the first go on as the
                // caret's block would on Enter (a list as the list).
                let more = continued_kind(&block.kind);
                text.trim_end_matches('\n')
                    .split('\n')
                    .enumerate()
                    .filter(|(i, l)| *i == 0 || !l.trim().is_empty())
                    .map(|(i, l)| {
                        let mut b = Block::new(BlockId(0), if i == 0 { BlockKind::Text } else { more.clone() });
                        b.text = inline_line(l);
                        b
                    })
                    .collect()
            }
        };
        self.paste_markdown_blocks(blocks);
        self.reset_coalesce();
    }

    /// Paste `text` literally (⌘⇧V): each line a block of the caret's
    /// kind, no Markdown read, so `**` stays `**`. One checkpoint.
    pub fn paste_plain(&mut self, text: &str) {
        self.pending_marks = None;
        if text.is_empty() {
            return;
        }
        if self.caret_cell().is_some() {
            self.paste_in_cell(text);
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.reset_coalesce();
        self.checkpoint();
        self.paste_target();
        let in_code = self
            .sel
            .and_then(|s| self.block_index(s.caret.block))
            .is_some_and(|i| matches!(self.doc.blocks[i].kind, BlockKind::Code { .. }));
        if in_code {
            self.insert_at_caret(&text);
        } else {
            let mut lines = text.lines();
            if let Some(first) = lines.next() {
                self.insert_at_caret(first);
            }
            let rest: Vec<&str> = lines.collect();
            if !rest.is_empty() {
                // The first line break as Enter makes it; the other lines
                // are built here and put in at once.
                self.split_at_caret();
                self.put_lines_at_caret(&rest);
            }
        }
        self.reset_coalesce();
    }

    /// After ⌘⇧V's first Enter, the caret at the start of the block it
    /// made: `lines` as if each were inserted there and Enter pressed
    /// before the next. The block after the first Enter keeps on as Enter
    /// makes it (a list as the list, the rest as paragraphs), each line
    /// takes the marks inserting would, and the text after the caret ends
    /// the last line. The note is looked through once, not once a line.
    fn put_lines_at_caret(&mut self, lines: &[&str]) {
        let Some(sel) = self.sel else { return };
        let Some(idx) = self.block_index(sel.caret.block) else { return };
        let (last, first) = (lines.len() - 1, &self.doc.blocks[idx]);
        if first.kind.is_atomic() || first.clip_name().is_some() || sel.caret.offset != 0 {
            // Not a block Enter makes: as before, line by line.
            for (i, line) in lines.iter().enumerate() {
                if i > 0 {
                    self.split_at_caret();
                }
                self.insert_at_caret(line);
            }
            return;
        }
        // The lines after the first are what Return makes after it (the
        // first block may be the caret's own, kept at a split at its
        // start: a ticked to-do's next lines are unticked).
        let (kind, depth) = (after_return(&first.kind), first.depth);
        let tail = std::mem::take(&mut self.doc.blocks[idx].text);
        let marks = tail.marks_at(0);
        let line_text = |line: &str, rest: RichText| {
            let mut t = rest;
            t.insert_plain(0, line, marks.clone());
            t
        };
        let ids = self.fresh_ids(last);
        let mut tail = Some(tail);
        let mut made = Vec::with_capacity(last);
        let mut text_of = |i: usize| line_text(lines[i], if i == last { tail.take().unwrap_or_default() } else { RichText::default() });
        self.doc.blocks[idx].text = text_of(0);
        for (i, id) in (1..=last).zip(ids) {
            let mut b = Block::new(id, kind.clone());
            b.text = text_of(i);
            b.depth = depth;
            made.push(b);
        }
        let end = made.last().map_or(self.doc.blocks[idx].id, |b| b.id);
        self.doc.blocks.splice(idx + 1..idx + 1, made);
        self.sel = Some(Sel::caret(Pos { block: end, offset: lines[last].len() }));
    }

    /// In a cell: a grid fills cells from there; other text goes in the
    /// cell (its lines as line breaks).
    fn paste_in_cell(&mut self, text: &str) {
        if !self.paste_grid(text) {
            let t = text.trim_end_matches(['\n', '\r']).replace("\r\n", "\n").replace('\t', " ");
            self.cells = None;
            if let Some((id, r)) = self.cell_range() {
                self.reset_coalesce();
                self.checkpoint();
                self.cell_put(id, r, &t);
                self.reset_coalesce();
            }
        }
    }

    /// Before a paste (after its checkpoint): the selection deleted, and a
    /// block with the caret in it, made at the end if there is none. On a
    /// block with no text of its own (a table, a divider, a picture), the
    /// caret goes to a new paragraph after it.
    pub(super) fn paste_target(&mut self) {
        if let Some(sel) = self.sel
            && !sel.is_collapsed()
        {
            let start = self.apply_delete_range(sel);
            self.sel = Some(Sel::caret(start));
        }
        let at = self.sel.and_then(|s| self.block_index(s.caret.block));
        let insert_at = match at {
            Some(i) if is_text_kind(&self.doc.blocks[i].kind) => return,
            Some(i) => i + 1,
            None => self.doc.blocks.len(),
        };
        let id = self.fresh_id();
        self.doc.blocks.insert(insert_at, Block::new(id, BlockKind::Text));
        self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
    }

    /// Splice parsed blocks in at the caret: the caret's block splits
    /// there; a first block that's a paragraph joins the left half (an
    /// empty left half gives way to the first block, whatever it is), a
    /// last paragraph takes the right half on its end. The caret ends
    /// after the pasted content. No checkpoint (the caller's).
    pub(super) fn paste_markdown_blocks(&mut self, mut parsed: Vec<Block>) {
        let Some(sel) = self.sel else { return };
        let Some(idx) = self.block_index(sel.caret.block) else { return };
        if parsed.is_empty() {
            return;
        }
        fn restamp(c: &mut Core, b: &mut Block, depth: u8) {
            b.id = c.fresh_id();
            // A pasted block isn't the one links point at.
            b.anchor = None;
            b.depth = (b.depth + depth).min(16);
            for ch in &mut b.children {
                restamp(c, ch, 0);
            }
        }
        let depth = self.doc.blocks[idx].depth;
        for b in &mut parsed {
            restamp(self, b, depth);
        }
        let head = &mut self.doc.blocks[idx];
        let tail = head.text.split_off(sel.caret.offset);
        let tail_kind = continued_kind(&head.kind);
        let mut rest = parsed.into_iter();
        let first = rest.next().expect("not empty");
        let mut inserted = Vec::new();
        let mut replaced = false;
        if first.kind == BlockKind::Text && first.depth == depth && first.children.is_empty() {
            head.text.append(&first.text);
        } else if head.text.is_empty() {
            // An empty left half gives way to the first block (an empty
            // bullet and a pasted `- x`: one bullet, not one in another).
            replaced = true;
            let anchor = head.anchor.take();
            *head = first;
            head.anchor = anchor;
        } else {
            inserted.push(first);
        }
        inserted.extend(rest);
        let last_at = idx + inserted.len();
        self.doc.blocks.splice(idx + 1..idx + 1, inserted);
        let last = &mut self.doc.blocks[last_at];
        let offset = last.text.len();
        // The right half: on the end of a last paragraph (or of the
        // caret's own block, everything having joined it), else a block
        // of its own after the paste.
        if last.kind == BlockKind::Text || (last_at == idx && !replaced) {
            last.text.append(&tail);
        } else if !tail.is_empty() {
            let id = self.fresh_id();
            let mut b = Block::new(id, tail_kind);
            b.text = tail;
            b.depth = depth;
            self.doc.blocks.insert(last_at + 1, b);
        }
        self.ensure_cell_ids();
        let id = self.doc.blocks[last_at].id;
        self.sel = Some(Sel::caret(Pos { block: id, offset }));
    }

    // ---- internal helpers ----

    /// Split the current block at the (collapsed) caret, moving sel to
    /// the start of the new block. No checkpoint.
    ///
    /// The new block inherits a list kind (Bullet/Ordered/Todo) so Enter
    /// in a list continues the list. Everything else — including Heading
    /// and Quote — splits into a plain Text block.
    pub(crate) fn split_at_caret(&mut self) {
        let Some(sel) = self.sel else { return };
        let Some(idx) = self.block_index(sel.caret.block) else { return };
        let current_kind = self.doc.blocks[idx].kind.clone();
        // Words hidden in a solid block all come out; a recording keeps
        // its name.
        let at = match &self.doc.blocks[idx] {
            b if b.clip_name().is_some() => b.text.len(),
            b if b.kind.is_atomic() => 0,
            _ => sel.caret.offset,
        };
        let new_kind = after_return(&current_kind);
        // At the very start of words: an empty block opens above, and the
        // block keeps its id, kind, tick and words, the caret in it (a
        // ticked to-do's tick stays on its words; an edit elsewhere to it
        // still lands on them).
        let b = &self.doc.blocks[idx];
        if at == 0 && !b.text.text.is_empty() && !b.kind.is_atomic() && b.clip_name().is_none() {
            let depth = b.depth;
            let mut above = Block::new(self.fresh_id(), new_kind);
            above.depth = depth;
            self.doc.blocks.insert(idx, above);
            self.sel = Some(Sel::caret(Pos { block: sel.caret.block, offset: 0 }));
            return;
        }
        let tail = self.doc.blocks[idx].text.split_off(at);
        let new_id = self.fresh_id();
        let mut new_block = Block::new(new_id, new_kind);
        new_block.text = tail;
        // At the same depth: a nested item's next item is nested too.
        new_block.depth = self.doc.blocks[idx].depth;
        self.doc.blocks.insert(idx + 1, new_block);
        self.sel = Some(Sel::caret(Pos { block: new_id, offset: 0 }));
    }

    /// Insert `text` at the collapsed caret. Assumes sel is set and the
    /// block exists. Advances the caret by `text.len()`. No checkpoint.
    pub(crate) fn insert_at_caret(&mut self, text: &str) {
        let Some(sel) = self.sel else { return };
        let caret = sel.caret;
        let Some(idx) = self.block_index(caret.block) else { return };
        let rt = &mut self.doc.blocks[idx].text;
        let pending = self.pending_marks.take();
        let marks = pending.clone().unwrap_or_else(|| rt.marks_at(caret.offset));
        rt.insert_plain(caret.offset, text, marks);
        self.pending_marks = sticky(pending);
        self.sel = Some(Sel::caret(Pos {
            block: caret.block,
            offset: caret.offset + text.len(),
        }));
    }

    fn on_atomic(&self, p: Pos) -> bool {
        self.block_index(p.block).is_some_and(|i| self.doc.blocks[i].kind.is_atomic())
    }

    /// A new empty paragraph right after block `idx` (same depth), with the
    /// caret in it. No checkpoint.
    fn paragraph_after(&mut self, idx: usize) -> BlockId {
        let id = self.fresh_id();
        let mut b = Block::new(id, BlockKind::Text);
        b.depth = self.doc.blocks[idx].depth;
        self.doc.blocks.insert(idx + 1, b);
        self.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        id
    }

    /// The caret to the paragraph right below block `id`, made if there's
    /// none. No undo step of its own.
    pub fn caret_below(&mut self, id: BlockId) {
        let Some(idx) = self.block_index(id) else { return };
        match self.doc.blocks.get(idx + 1) {
            Some(next) if matches!(next.kind, BlockKind::Text) => {
                self.sel = Some(Sel::caret(Pos { block: next.id, offset: 0 }));
            }
            _ => {
                self.paragraph_after(idx);
                self.touch();
            }
        }
    }

    /// Pictures (or other blocks without text) after the caret's block, in
    /// order; the caret's block is replaced if it's an empty paragraph. The
    /// caret ends in a paragraph after the last one (a new one unless a
    /// paragraph is already there). One undo step. Nothing for no kinds.
    /// A picture's shown width (`None`: its natural size), as one undo
    /// step. Nothing happens if it isn't a picture or the width is the same.
    pub fn set_image_width(&mut self, id: BlockId, width: Option<f32>) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let BlockKind::Image { width: w, .. } = &self.doc.blocks[idx].kind else { return false };
        if *w == width {
            return false;
        }
        self.checkpoint();
        if let BlockKind::Image { width: w, .. } = &mut self.doc.blocks[idx].kind {
            *w = width;
        }
        true
    }

    /// A picture's alt text (also its caption), trimmed; empty is none.
    /// One undo step. Nothing happens if it isn't a picture or it's the
    /// same.
    pub fn set_image_alt(&mut self, id: BlockId, alt: &str) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let BlockKind::Image { alt: a, .. } = &self.doc.blocks[idx].kind else { return false };
        let alt = Some(alt.trim().to_string()).filter(|s| !s.is_empty());
        if *a == alt {
            return false;
        }
        self.checkpoint();
        if let BlockKind::Image { alt: a, .. } = &mut self.doc.blocks[idx].kind {
            *a = alt;
        }
        true
    }

    /// A picture's file swapped for `src`, shown at `width`; its alt text
    /// stays (Replace…). One undo step. Nothing happens if it isn't a
    /// picture or nothing changes.
    pub fn set_image_src(&mut self, id: BlockId, src: String, width: Option<f32>) -> bool {
        let Some(idx) = self.block_index(id) else { return false };
        let BlockKind::Image { src: s, width: w, .. } = &self.doc.blocks[idx].kind else { return false };
        if *s == src && *w == width {
            return false;
        }
        self.checkpoint();
        if let BlockKind::Image { src: s, width: w, .. } = &mut self.doc.blocks[idx].kind {
            *s = src;
            *w = width;
        }
        true
    }

    pub fn insert_blocks(&mut self, kinds: Vec<BlockKind>) {
        let idx = self.sel.and_then(|s| self.block_index(s.caret.block));
        let (at, replace) = match idx {
            Some(i) => {
                let b = &self.doc.blocks[i];
                let empty_para = matches!(b.kind, BlockKind::Text) && b.text.text.is_empty() && b.children.is_empty();
                (if empty_para { i } else { i + 1 }, empty_para)
            }
            None => (self.doc.blocks.len(), false),
        };
        self.insert_blocks_at(at, replace, kinds);
    }

    /// Where blocks pasted now would go, kept by block id so edits made
    /// before they arrive don't move it: before the block at gap `at` (a
    /// drop), or, with no gap, as `insert_blocks` would put them (after
    /// the caret's block, in place of it if it's an empty paragraph).
    pub fn place_for(&self, at: Option<usize>) -> PastePlace {
        match at {
            Some(at) => self.doc.blocks.get(at).map_or(PastePlace::End, |b| PastePlace::Before(b.id)),
            None => self
                .sel
                .and_then(|s| self.doc.blocks.iter().find(|b| b.id == s.caret.block))
                .map_or(PastePlace::End, |b| PastePlace::After(b.id)),
        }
    }

    /// `kinds` put in at `place`, as one undo step (the end of the note if
    /// its block has gone meanwhile). With `caret`, the caret goes after
    /// them, as a paste's does; without, it stays where he left it. The
    /// last one's id: a later paste at the same place goes after it.
    pub fn insert_blocks_at_place(&mut self, place: PastePlace, kinds: Vec<BlockKind>, caret: bool) -> Option<BlockId> {
        if kinds.is_empty() {
            return None;
        }
        let n = kinds.len();
        let ix = |id: BlockId| self.doc.blocks.iter().position(|b| b.id == id);
        let (at, replace) = match place {
            PastePlace::Before(id) => (ix(id).unwrap_or(self.doc.blocks.len()), false),
            PastePlace::After(id) => match ix(id) {
                Some(i) => {
                    let b = &self.doc.blocks[i];
                    let empty = matches!(b.kind, BlockKind::Text) && b.text.text.is_empty() && b.children.is_empty();
                    if empty { (i, true) } else { (i + 1, false) }
                }
                None => (self.doc.blocks.len(), false),
            },
            PastePlace::End => (self.doc.blocks.len(), false),
        };
        let sel = self.sel;
        self.insert_blocks_at(at, replace, kinds);
        let last = self.doc.blocks.get(at.min(self.doc.blocks.len()) + n - 1).map(|b| b.id);
        // Without `caret`, his caret stays, unless its block was the empty
        // one replaced.
        if !caret
            && let Some(s) = sel
            && [s.anchor.block, s.caret.block].iter().all(|id| self.doc.blocks.iter().any(|b| b.id == *id))
        {
            self.sel = Some(s);
        }
        last
    }

    /// `insert_blocks` at gap `at` (0: before the first block), e.g. where
    /// files were dropped; `replace` takes out the block at `at` first.
    pub fn insert_blocks_at(&mut self, at: usize, replace: bool, kinds: Vec<BlockKind>) {
        if kinds.is_empty() {
            return;
        }
        self.pending_marks = None;
        self.reset_coalesce();
        self.checkpoint();
        let at = at.min(self.doc.blocks.len());
        let depth = if replace {
            let d = self.doc.blocks[at].depth;
            self.doc.blocks.remove(at);
            d
        } else {
            0
        };
        let n = kinds.len();
        for (k, kind) in kinds.into_iter().enumerate() {
            let id = self.fresh_id();
            let mut b = Block::new(id, kind);
            b.depth = depth;
            self.doc.blocks.insert(at + k, b);
        }
        self.ensure_cell_ids();
        let last = at + n - 1;
        match self.doc.blocks.get(last + 1) {
            Some(next) if matches!(next.kind, BlockKind::Text) => {
                self.sel = Some(Sel::caret(Pos { block: next.id, offset: 0 }));
            }
            _ => {
                self.paragraph_after(last);
            }
        }
    }

    /// Delete the range between anchor and caret. Returns the position
    /// the caret should land at (the start of the range, document order).
    /// No checkpoint — callers checkpoint.
    pub(crate) fn apply_delete_range(&mut self, sel: Sel) -> Pos {
        let (start, end) = self.ordered(sel);
        // In one cell: its text only.
        if start.block == end.block && self.block_index(start.block).is_none() {
            if let Some(rt) = self.text_mut(start.block) {
                let e = rt.text.floor_char_boundary(end.offset.min(rt.text.len()));
                let s = rt.text.floor_char_boundary(start.offset.min(e));
                rt.delete(s..e);
                return Pos { block: start.block, offset: s };
            }
            return start;
        }
        let Some(si) = self.block_index(start.block) else { return start };
        let Some(ei) = self.block_index(end.block) else { return start };
        if si == ei {
            if !self.doc.blocks[si].kind.is_atomic() {
                self.doc.blocks[si].text.delete(start.offset..end.offset);
            }
        } else if self.doc.blocks[si].kind.is_atomic() || self.doc.blocks[ei].kind.is_atomic() {
            // A picture or divider at either end goes whole: what's left
            // of the text block at the other end (if any) stays a block of
            // its own.
            let start_atomic = self.doc.blocks[si].kind.is_atomic();
            let end_atomic = self.doc.blocks[ei].kind.is_atomic();
            if !start_atomic {
                let len = self.doc.blocks[si].text.len();
                self.doc.blocks[si].text.delete(start.offset..len);
            }
            if !end_atomic {
                self.doc.blocks[ei].text.delete(0..end.offset);
            }
            let from = if start_atomic { si } else { si + 1 };
            let to = if end_atomic { ei } else { ei - 1 };
            if from <= to {
                self.doc.blocks.drain(from..=to);
            }
            if start_atomic && end_atomic {
                // Both ends were blocks of their own: an empty paragraph
                // where they were.
                let id = self.fresh_id();
                self.doc.blocks.insert(si, Block::new(id, BlockKind::Text));
                return Pos { block: id, offset: 0 };
            }
            return if start_atomic {
                Pos { block: self.doc.blocks[si].id, offset: 0 }
            } else {
                start
            };
        } else {
            let end_rt = &self.doc.blocks[ei].text;
            let tail = end_rt.slice(end.offset..end_rt.len());
            let start_rt = &mut self.doc.blocks[si].text;
            let start_len = start_rt.len();
            start_rt.replace(start.offset..start_len, &tail);
            // Remove the (ei - si) blocks after `si`.
            for _ in 0..(ei - si) {
                self.doc.blocks.remove(si + 1);
            }
        }
        start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(id: BlockId, offset: usize) -> Pos {
        Pos { block: id, offset }
    }

    #[test]
    fn insert_creates_block_if_empty() {
        let mut c = Core::empty();
        c.insert("hi");
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "hi");
        assert_eq!(c.sel.unwrap().caret.offset, 2);
        check_doc(&c);
    }

    #[test]
    fn insert_at_mid_offset() {
        let mut c = Core::empty();
        c.insert("hello");
        let b = c.doc.blocks[0].id;
        c.set_sel(Sel::caret(pos(b, 2)));
        c.insert("Y");
        assert_eq!(c.doc.blocks[0].text.text, "heYllo");
        assert_eq!(c.sel.unwrap().caret.offset, 3);
        check_doc(&c);
    }

    #[test]
    fn backspace_within_block() {
        let mut c = Core::empty();
        c.insert("abc");
        c.backspace();
        assert_eq!(c.doc.blocks[0].text.text, "ab");
        check_doc(&c);
    }

    #[test]
    fn backspace_at_start_merges_with_previous() {
        let mut c = Core::empty();
        c.insert("one");
        c.split();
        c.insert("two");
        c.set_sel(Sel::caret(pos(c.doc.blocks[1].id, 0)));
        c.backspace();
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "onetwo");
        assert_eq!(c.sel.unwrap().caret.offset, 3);
        check_doc(&c);
    }

    #[test]
    fn split_in_middle() {
        let mut c = Core::empty();
        c.insert("hello");
        c.set_sel(Sel::caret(pos(c.doc.blocks[0].id, 2)));
        c.split();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[0].text.text, "he");
        assert_eq!(c.doc.blocks[1].text.text, "llo");
        check_doc(&c);
    }

    #[test]
    fn delete_forward_merges_next() {
        let mut c = Core::empty();
        c.insert("one");
        c.split();
        c.insert("two");
        c.set_sel(Sel::caret(pos(c.doc.blocks[0].id, 3)));
        c.delete_forward();
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "onetwo");
        check_doc(&c);
    }

    #[test]
    fn consecutive_inserts_collapse_to_one_undo() {
        let mut c = Core::empty();
        c.insert("a");
        c.insert("b");
        c.insert("c");
        assert_eq!(c.doc.blocks[0].text.text, "abc");
        c.undo();
        assert!(c.doc.blocks.is_empty());
        check_doc(&c);
    }

    #[test]
    fn nav_breaks_the_coalesce_run() {
        let mut c = Core::empty();
        c.insert("ab");
        c.move_left();
        c.insert("X");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "ab");
        check_doc(&c);
    }

    #[test]
    fn delete_selection_within_block() {
        let mut c = Core::empty();
        c.insert("hello world");
        let b = c.doc.blocks[0].id;
        c.sel = Some(Sel { anchor: pos(b, 5), caret: pos(b, 11) });
        assert!(c.delete_selection());
        assert_eq!(c.doc.blocks[0].text.text, "hello");
        assert_eq!(c.sel.unwrap().caret.offset, 5);
        assert!(c.sel.unwrap().is_collapsed());
        check_doc(&c);
    }

    #[test]
    fn delete_selection_across_blocks_merges() {
        let mut c = Core::empty();
        c.insert("one");
        c.split();
        c.insert("two");
        c.split();
        c.insert("three");
        let b0 = c.doc.blocks[0].id;
        let b2 = c.doc.blocks[2].id;
        c.sel = Some(Sel { anchor: pos(b0, 1), caret: pos(b2, 3) });
        c.delete_selection();
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "oee");
        check_doc(&c);
    }

    #[test]
    fn insert_replaces_selection() {
        let mut c = Core::empty();
        c.insert("hello");
        let b = c.doc.blocks[0].id;
        c.sel = Some(Sel { anchor: pos(b, 0), caret: pos(b, 5) });
        c.insert("Hi");
        assert_eq!(c.doc.blocks[0].text.text, "Hi");
        check_doc(&c);
    }

    #[test]
    fn selected_text_across_blocks() {
        let mut c = Core::empty();
        c.insert("abcd");
        c.split();
        c.insert("efgh");
        let b0 = c.doc.blocks[0].id;
        let b1 = c.doc.blocks[1].id;
        let sel = Sel { anchor: pos(b0, 1), caret: pos(b1, 3) };
        assert_eq!(c.selected_text(sel), "bcd\nefg");
        check_doc(&c);
    }

    #[test]
    fn paste_markdown_table_builds_table_block() {
        let mut c = Core::empty();
        c.paste("| a | b |\n| :--- | ---: |\n| 1 | 2 |\n");
        assert_eq!(c.doc.blocks.len(), 1);
        assert!(matches!(c.doc.blocks[0].kind, BlockKind::Table(_)));
        check_doc(&c);
    }

    /// A core with one block of `kind` holding `text`, the caret at `at`.
    fn pasting_into(kind: BlockKind, text: &str, at: usize) -> Core {
        let mut doc = Document::default();
        let mut b = Block::new(BlockId(1), kind);
        b.text = RichText::plain(text.to_string());
        doc.blocks.push(b);
        let mut c = Core::new(doc);
        c.sel = Some(Sel::caret(pos(BlockId(1), at)));
        c
    }

    /// `(text, bold, code)` per run.
    fn marked(t: &RichText) -> Vec<(&str, bool, bool)> {
        t.spans().map(|(r, m)| (&t.text[r], m.bold, m.code)).collect()
    }

    const REPRO: &str = "**What's in the repo**\n\n- **`rattle/`**: the language itself\n- **`antt/`**: the proof checker\n\n**Caveats**\n";

    #[test]
    fn paste_inline_markdown_into_empty_block() {
        let mut c = Core::empty();
        c.paste("**a** b");
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Text);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("a", true), (" b", false)]);
        check_doc(&c);
    }

    #[test]
    fn paste_markdown_answer_makes_blocks_without_blank_ones() {
        let mut c = pasting_into(BlockKind::Text, "", 0);
        c.paste(REPRO);
        let kinds: Vec<_> = c.doc.blocks.iter().map(|b| b.kind.clone()).collect();
        assert_eq!(kinds, vec![BlockKind::Text, BlockKind::Bullet, BlockKind::Bullet, BlockKind::Text]);
        assert!(c.doc.blocks.iter().all(|b| !b.text.is_empty()), "no empty paragraphs");
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("What's in the repo", true)]);
        assert_eq!(
            marked(&c.doc.blocks[1].text),
            vec![("rattle/", true, true), (": the language itself", false, false)]
        );
        assert_eq!(marked(&c.doc.blocks[2].text)[0], ("antt/", true, true));
        assert_eq!(runs(&c.doc.blocks[3].text), vec![("Caveats", true)]);
        // The caret after the paste.
        assert_eq!(c.sel.unwrap().caret, pos(c.doc.blocks[3].id, "Caveats".len()));
        check_doc(&c);
    }

    /// Pasted Markdown still turns into formatting: bold, italic, code, a
    /// link and a list, with spaces next to the marks.
    #[test]
    fn paste_markdown_turns_marks_links_and_lists_into_formatting() {
        let mut c = pasting_into(BlockKind::Text, "", 0);
        c.paste("**Ferry number:** `%d` with *nets* [a link](https://x.y) there\n\n- one **two**\n- three\n");
        let kinds: Vec<_> = c.doc.blocks.iter().map(|b| b.kind.clone()).collect();
        assert_eq!(kinds, vec![BlockKind::Text, BlockKind::Bullet, BlockKind::Bullet]);
        let t = &c.doc.blocks[0].text;
        assert_eq!(t.text, "Ferry number: %d with nets a link there");
        let at = |s: &str| t.marks_at_run(t.text.find(s).unwrap());
        assert!(at("Ferry").bold);
        assert!(!at(" %d").bold, "the space after the bold is plain");
        assert!(at("%d").code);
        assert!(at("nets").italic);
        assert_eq!(at("a link").link.as_deref(), Some("https://x.y"));
        assert_eq!(runs(&c.doc.blocks[1].text), vec![("one ", false), ("two", true)]);
        assert_eq!(c.doc.blocks[2].text.text, "three");
        check_doc(&c);
    }

    #[test]
    fn paste_markdown_answer_mid_sentence_splits_around_it() {
        let mut c = pasting_into(BlockKind::Text, "hello world", 6);
        c.paste(REPRO);
        let texts: Vec<_> = c.doc.blocks.iter().map(|b| b.text.text.as_str()).collect();
        assert_eq!(texts, vec!["hello What's in the repo", "rattle/: the language itself", "antt/: the proof checker", "Caveatsworld"]);
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Bullet);
        assert_eq!(c.sel.unwrap().caret, pos(c.doc.blocks[3].id, "Caveats".len()));
        check_doc(&c);
    }

    #[test]
    fn paste_list_at_start_of_text_leaves_no_empty_block() {
        let mut c = pasting_into(BlockKind::Text, "world", 0);
        c.paste("- a\n- b\n");
        let texts: Vec<_> = c.doc.blocks.iter().map(|b| (b.kind.clone(), b.text.text.as_str())).collect();
        assert_eq!(
            texts,
            vec![(BlockKind::Bullet, "a"), (BlockKind::Bullet, "b"), (BlockKind::Text, "world")]
        );
        check_doc(&c);
    }

    #[test]
    fn paste_bullets_into_empty_bullet_doesnt_nest() {
        let mut c = pasting_into(BlockKind::Bullet, "", 0);
        c.paste("- a\n- b");
        assert_eq!(c.doc.blocks.len(), 2);
        assert!(c.doc.blocks.iter().all(|b| b.kind == BlockKind::Bullet && b.depth == 0));
        check_doc(&c);
    }

    #[test]
    fn paste_inline_markdown_mid_sentence() {
        let mut c = pasting_into(BlockKind::Text, "hello world", 6);
        c.paste("x **y** z ");
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hello x ", false), ("y", true), (" z world", false)]
        );
        assert_eq!(c.sel.unwrap().caret.offset, "hello x y z ".len());
        check_doc(&c);
    }

    #[test]
    fn paste_heading_syntax_into_text_stays_words() {
        let mut c = pasting_into(BlockKind::Text, "chapter ", 8);
        c.paste("# 1");
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Text);
        assert_eq!(c.doc.blocks[0].text.text, "chapter # 1");
        check_doc(&c);
    }

    #[test]
    fn paste_lines_of_words_into_text_take_inline_rules() {
        let mut c = pasting_into(BlockKind::Text, "ab", 1);
        c.paste("one **two**\n\nthree");
        let texts: Vec<_> = c.doc.blocks.iter().map(|b| b.text.text.as_str()).collect();
        assert_eq!(texts, vec!["aone two", "threeb"], "the blank line is no block");
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("aone ", false), ("two", true)]);
        check_doc(&c);
    }

    #[test]
    fn paste_into_code_block_is_literal() {
        let mut c = pasting_into(BlockKind::Code { lang: None }, "", 0);
        c.paste("**a**\n- b\n\n# c");
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "**a**\n- b\n\n# c");
        assert!(c.doc.blocks[0].text.runs.iter().all(|r| r.marks == Marks::default()));
        check_doc(&c);
    }

    #[test]
    fn each_paste_is_one_undo_step() {
        let mut c = pasting_into(BlockKind::Text, "hello world", 6);
        c.paste(REPRO);
        c.undo();
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "hello world");
        c.paste("x **y**");
        c.paste("- a\n- b");
        c.undo();
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(c.doc.blocks[0].text.text, "hello x yworld");
        check_doc(&c);
    }

    #[test]
    fn paste_plain_keeps_markdown_literal() {
        let mut c = Core::empty();
        c.paste_plain("**a**\n- b");
        let texts: Vec<_> = c.doc.blocks.iter().map(|b| (b.kind.clone(), b.text.text.as_str())).collect();
        assert_eq!(texts, vec![(BlockKind::Text, "**a**"), (BlockKind::Text, "- b")]);
        assert!(c.doc.blocks.iter().all(|b| b.text.runs.iter().all(|r| r.marks == Marks::default())));
        c.undo();
        assert!(c.doc.blocks.is_empty());
        check_doc(&c);
    }

    #[test]
    fn paste_multiline_splits_blocks_in_one_undo() {
        let mut c = Core::empty();
        c.paste("one\ntwo\nthree");
        assert_eq!(c.doc.blocks.len(), 3);
        assert_eq!(c.doc.blocks[0].text.text, "one");
        assert_eq!(c.doc.blocks[1].text.text, "two");
        assert_eq!(c.doc.blocks[2].text.text, "three");
        c.undo();
        assert!(c.doc.blocks.is_empty());
        check_doc(&c);
    }

    // ---- formatting survives edits ----

    use crate::text::tests::check_invariants;
    use crate::Document;

    fn bold() -> Marks {
        Marks { bold: true, ..Marks::default() }
    }

    fn rt(parts: &[(&str, Marks)]) -> RichText {
        let mut t = RichText::default();
        for (s, m) in parts {
            t.push(s, m.clone());
        }
        t
    }

    /// "hi " + bold "there" + " you"
    fn hi_there_you() -> RichText {
        rt(&[("hi ", Marks::default()), ("there", bold()), (" you", Marks::default())])
    }

    /// A Core whose blocks have the given texts, caret at `(block 0, at)`.
    #[test]
    fn inserting_a_link_is_one_undo_step() {
        let (mut c, ids) = core_with(vec![RichText::plain("see ")], 4);
        for ch in ["[", "[", "a", "r", "t"] {
            c.insert(ch);
        }
        assert_eq!(c.doc.blocks[0].text.text, "see [[art");
        c.insert_link(ids[0], 4..9, "Nine Red Buoys", "note:131a");
        assert_eq!(c.doc.blocks[0].text.text, "see Nine Red Buoys");
        assert_eq!(c.sel.unwrap().caret, pos(ids[0], 18), "after the link");
        let m = c.doc.blocks[0].text.marks_at(6);
        assert_eq!(m.link.as_deref(), Some("note:131a"));
        c.insert(" x");
        assert!(c.doc.blocks[0].text.spans().last().unwrap().1.link.is_none(), "typing after isn't the link");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "see Nine Red Buoys");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "see [[art", "one step back is the typed query");
    }

    #[test]
    fn an_anchor_survives_split_move_indent_and_undo() {
        let (mut c, ids) = core_with(vec![RichText::plain("first"), RichText::plain("second half")], 0);
        c.insert("x");
        let a = c.anchor_block(ids[1]).unwrap();
        assert_eq!(c.anchor_block(ids[1]).unwrap(), a, "made once");
        let anchor_of = |c: &Core, id: BlockId| c.doc.blocks.iter().find(|b| b.id == id).and_then(|b| b.anchor.clone());
        // Split: it stays with the first half.
        c.set_sel(Sel::caret(pos(ids[1], 6)));
        c.split();
        assert_eq!(anchor_of(&c, ids[1]).as_deref(), Some(a.as_str()));
        assert_eq!(c.doc.blocks[2].anchor, None, "the second half has none");
        // Move up and indent.
        c.set_sel(Sel::caret(pos(ids[1], 0)));
        c.move_block_up();
        assert_eq!(c.doc.blocks[0].id, ids[1]);
        c.set_sel(Sel::caret(pos(ids[0], 0)));
        c.indent();
        assert_eq!(anchor_of(&c, ids[1]).as_deref(), Some(a.as_str()));
        // Undo everything, past the anchoring: still there.
        while c.undo() {}
        assert_eq!(c.doc.blocks[1].text.text, "second half");
        assert_eq!(anchor_of(&c, ids[1]).as_deref(), Some(a.as_str()));
        while c.redo() {}
        assert_eq!(anchor_of(&c, ids[1]).as_deref(), Some(a.as_str()));
        // Deleting the block drops it.
        let i = c.block_index(ids[1]).unwrap();
        c.remove_block(i);
        assert!(c.doc.blocks.iter().all(|b| b.anchor.is_none()));
    }

    #[test]
    fn pasted_blocks_have_no_anchor() {
        let (mut c, _) = core_with(vec![RichText::plain("x")], 1);
        c.paste("# A heading ^ab12cd\n\nmore ^zz99zz\n");
        assert!(c.doc.blocks.iter().all(|b| b.anchor.is_none()));
    }

    fn core_with(texts: Vec<RichText>, at: usize) -> (Core, Vec<BlockId>) {
        let mut doc = Document::default();
        for (i, t) in texts.into_iter().enumerate() {
            let mut b = Block::new(BlockId(i as u64 + 1), BlockKind::Text);
            b.text = t;
            doc.blocks.push(b);
        }
        let ids: Vec<BlockId> = doc.blocks.iter().map(|b| b.id).collect();
        let mut c = Core::new(doc);
        c.set_sel(Sel::caret(pos(ids[0], at)));
        (c, ids)
    }

    pub(super) fn check_doc(c: &Core) {
        for b in &c.doc.blocks {
            check_invariants(&b.text);
        }
    }

    /// `(text, bold)` per run, for compact assertions.
    fn runs(t: &RichText) -> Vec<(&str, bool)> {
        t.spans().map(|(r, m)| (&t.text[r], m.bold)).collect()
    }

    #[test]
    fn typing_at_end_keeps_bold() {
        let (mut c, _) = core_with(vec![hi_there_you()], 12);
        c.insert("!");
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("there", true), (" you!", false)]
        );
    }

    #[test]
    fn typing_inside_bold_is_bold() {
        let (mut c, _) = core_with(vec![hi_there_you()], 5); // "hi th|ere"
        c.insert("!");
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("th!ere", true), (" you", false)]
        );
    }

    #[test]
    fn typing_right_after_bold_continues_it() {
        let (mut c, _) = core_with(vec![hi_there_you()], 8); // "there|"
        c.insert("!");
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("there!", true), (" you", false)]
        );
    }

    #[test]
    fn backspace_inside_and_outside_bold() {
        let (mut c, ids) = core_with(vec![hi_there_you()], 6); // "hi the|re"
        c.backspace();
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("thre", true), (" you", false)]
        );
        c.set_sel(Sel::caret(pos(ids[0], 11))); // end: "… you|"
        c.backspace();
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("thre", true), (" yo", false)]
        );
    }

    #[test]
    fn backspace_whole_bold_word_merges_plain_neighbours() {
        let mut t = rt(&[("a", Marks::default()), ("b", bold()), ("c", Marks::default())]);
        check_invariants(&t);
        let (mut c, _) = core_with(vec![std::mem::take(&mut t)], 2);
        c.backspace();
        check_doc(&c);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("ac", false)]);
    }

    #[test]
    fn delete_forward_inside_bold() {
        let (mut c, _) = core_with(vec![hi_there_you()], 3); // "hi |there"
        c.delete_forward();
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("here", true), (" you", false)]
        );
    }

    #[test]
    fn enter_in_middle_of_bold_keeps_both_halves() {
        let (mut c, _) = core_with(vec![hi_there_you()], 5); // "hi th|ere you"
        c.split();
        check_doc(&c);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("hi ", false), ("th", true)]);
        assert_eq!(runs(&c.doc.blocks[1].text), vec![("ere", true), (" you", false)]);
    }

    #[test]
    fn merge_formatted_blocks_with_backspace_and_delete() {
        let a = rt(&[("one ", Marks::default()), ("two", bold())]);
        let b = rt(&[("three", bold()), (" four", Marks::default())]);
        // Backspace at the start of block 2 merges into block 1.
        let (mut c, ids) = core_with(vec![a.clone(), b.clone()], 0);
        c.set_sel(Sel::caret(pos(ids[1], 0)));
        c.backspace();
        check_doc(&c);
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("one ", false), ("twothree", true), (" four", false)]
        );
        assert_eq!(c.sel.unwrap().caret, pos(ids[0], 7));
        // Delete at the end of block 1 does the same.
        let (mut c, _) = core_with(vec![a, b], 7);
        c.delete_forward();
        check_doc(&c);
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("one ", false), ("twothree", true), (" four", false)]
        );
    }

    #[test]
    fn delete_selection_across_bold_boundary_in_one_block() {
        let (mut c, ids) = core_with(vec![hi_there_you()], 0);
        // "h[i th]ere you"
        c.set_sel(Sel { anchor: pos(ids[0], 1), caret: pos(ids[0], 5) });
        c.backspace();
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("h", false), ("ere", true), (" you", false)]
        );
    }

    #[test]
    fn delete_selection_across_blocks_keeps_both_ends() {
        let a = hi_there_you();
        let b = rt(&[("big", bold()), (" end", Marks::default())]);
        let (mut c, ids) = core_with(vec![a, b], 0);
        // "hi th[ere you" ⏎ "b]ig end"
        c.set_sel(Sel { anchor: pos(ids[0], 5), caret: pos(ids[1], 1) });
        c.delete_selection();
        check_doc(&c);
        assert_eq!(c.doc.blocks.len(), 1);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("hi ", false), ("thig", true), (" end", false)]
        );
    }

    #[test]
    fn typing_after_link_does_not_extend_it() {
        let link = Marks { link: Some("https://example.com".into()), ..Marks::default() };
        let t = rt(&[("see ", Marks::default()), ("docs", link.clone())]);
        let (mut c, ids) = core_with(vec![t], 8);
        c.insert("!");
        check_doc(&c);
        let t = &c.doc.blocks[0].text;
        assert_eq!(t.text, "see docs!");
        let spans: Vec<_> = t.spans().map(|(r, m)| (&t.text[r], m.link.is_some())).collect();
        assert_eq!(spans, vec![("see ", false), ("docs", true), ("!", false)]);
        // Typing inside the link stays in it.
        c.set_sel(Sel::caret(pos(ids[0], 6)));
        c.insert("X");
        check_doc(&c);
        let t = &c.doc.blocks[0].text;
        let spans: Vec<_> = t.spans().map(|(r, m)| (&t.text[r], m.link.is_some())).collect();
        assert_eq!(spans, vec![("see ", false), ("doXcs", true), ("!", false)]);
    }

    #[test]
    fn multibyte_edits_keep_runs_on_char_boundaries() {
        let t = rt(&[("你", Marks::default()), ("好🙂", bold()), ("é", Marks::default())]);
        let (mut c, ids) = core_with(vec![t], 6); // after 好
        c.insert("!");
        check_doc(&c);
        assert_eq!(
            runs(&c.doc.blocks[0].text),
            vec![("你", false), ("好!🙂", true), ("é", false)]
        );
        // Backspace removes the whole emoji (4 bytes), not one byte.
        c.set_sel(Sel::caret(pos(ids[0], 11)));
        c.backspace();
        check_doc(&c);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("你", false), ("好!", true), ("é", false)]);
        // Enter between 你 and 好.
        c.set_sel(Sel::caret(pos(ids[0], 3)));
        c.split();
        check_doc(&c);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("你", false)]);
        assert_eq!(runs(&c.doc.blocks[1].text), vec![("好!", true), ("é", false)]);
    }

    #[test]
    fn inline_mark_keeps_earlier_formatting_in_block() {
        // Bold "a" already in the block, then type `*b*` after it.
        let t = rt(&[("a", bold()), (" ", Marks::default())]);
        let (mut c, _) = core_with(vec![t], 2);
        c.insert("*");
        c.insert("b");
        c.insert("*");
        check_doc(&c);
        let t = &c.doc.blocks[0].text;
        assert_eq!(t.text, "a b");
        let spans: Vec<_> =
            t.spans().map(|(r, m)| (&t.text[r], m.bold, m.italic)).collect();
        assert_eq!(spans, vec![("a", true, false), (" ", false, false), ("b", false, true)]);
    }

    #[test]
    fn markdown_block_shortcut_keeps_formatting_after_prefix() {
        // Caret at the start of "bold rest", then type "# ".
        let t = rt(&[("bold", bold()), (" rest", Marks::default())]);
        let (mut c, _) = core_with(vec![t], 0);
        c.insert("#");
        c.insert(" ");
        check_doc(&c);
        assert!(matches!(c.doc.blocks[0].kind, BlockKind::Heading { level: 1 }));
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("bold", true), (" rest", false)]);
    }

    // ---- typing after an inline Markdown shortcut ----

    /// Type `s` one char at a time, like the keyboard does.
    fn type_str(c: &mut Core, s: &str) {
        for ch in s.chars() {
            c.insert(&ch.to_string());
        }
    }

    /// `(text, marks)` per run.
    fn spans(t: &RichText) -> Vec<(&str, Marks)> {
        t.spans().map(|(r, m)| (&t.text[r], m.clone())).collect()
    }

    fn shortcut_cases() -> Vec<(&'static str, Marks)> {
        vec![
            ("**", Marks { bold: true, ..Marks::default() }),
            ("*", Marks { italic: true, ..Marks::default() }),
            ("`", Marks { code: true, ..Marks::default() }),
            ("~~", Marks { strike: true, ..Marks::default() }),
        ]
    }

    #[test]
    fn typing_after_inline_shortcut_is_plain() {
        for (delim, marked) in shortcut_cases() {
            let mut c = Core::empty();
            type_str(&mut c, &format!("hi {delim}there{delim}"));
            assert!(c.pending_marks.is_some(), "{delim}: shortcut should set pending_marks");
            type_str(&mut c, "!");
            check_doc(&c);
            assert_eq!(
                spans(&c.doc.blocks[0].text),
                vec![("hi ", Marks::default()), ("there", marked), ("!", Marks::default())],
                "after {delim}"
            );
        }
    }

    #[test]
    fn pending_marks_are_used_once() {
        for (delim, marked) in shortcut_cases() {
            let mut c = Core::empty();
            type_str(&mut c, &format!("hi {delim}there{delim}"));
            type_str(&mut c, "!");
            assert!(c.pending_marks.is_none(), "{delim}: taken by the first char");
            // The second char follows a plain run now, so it's plain anyway.
            type_str(&mut c, "?");
            check_doc(&c);
            assert_eq!(
                spans(&c.doc.blocks[0].text),
                vec![("hi ", Marks::default()), ("there", marked), ("!?", Marks::default())],
                "after {delim}"
            );
        }
    }

    #[test]
    fn moving_away_and_back_after_shortcut_continues_bold() {
        let mut c = Core::empty();
        type_str(&mut c, "hi **there**");
        c.move_left();
        assert!(c.pending_marks.is_none(), "a caret move clears pending_marks");
        c.move_right();
        type_str(&mut c, "!");
        check_doc(&c);
        assert_eq!(runs(&c.doc.blocks[0].text), vec![("hi ", false), ("there!", true)]);
    }

    #[test]
    fn other_selection_changes_clear_pending_marks() {
        let fresh = || {
            let mut c = Core::empty();
            type_str(&mut c, "hi **there**");
            assert!(c.pending_marks.is_some());
            c
        };
        let ops: Vec<(&str, fn(&mut Core))> = vec![
            ("set_sel", |c| { let s = c.sel.unwrap(); c.set_sel(s) }),
            ("extend_left", |c| c.extend_left()),
            ("move_home", |c| c.move_home()),
            ("undo", |c| { c.undo(); }),
            ("split", |c| c.split()),
            ("backspace", |c| c.backspace()),
            ("delete_forward", |c| c.delete_forward()),
            ("paste", |c| c.paste("x")),
            ("move_block_up", |c| c.move_block_up()),
        ];
        for (name, op) in ops {
            let mut c = fresh();
            op(&mut c);
            assert!(c.pending_marks.is_none(), "{name} should clear pending_marks");
            check_doc(&c);
        }
        let mut c = fresh();
        c.undo();
        c.pending_marks = Some(Marks::default());
        c.redo();
        assert!(c.pending_marks.is_none(), "redo should clear pending_marks");
    }

    // ---- replace_in_block (input method path) ----

    fn one_block(text: &str) -> (Core, BlockId) {
        let mut doc = Document::default();
        let id = BlockId(1);
        let mut b = Block::new(id, BlockKind::Text);
        b.text = RichText::plain(text.to_string());
        doc.blocks.push(b);
        let mut core = Core::new(doc);
        core.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        (core, id)
    }

    fn text(core: &Core) -> &str {
        &core.doc.blocks[0].text.text
    }

    #[test]
    fn replace_in_block_replaces_and_puts_caret_after() {
        let (mut core, id) = one_block("cafe!");
        core.replace_in_block(id, 3..4, "\u{e9}");
        assert_eq!(text(&core), "caf\u{e9}!");
        assert_eq!(core.sel, Some(Sel::caret(Pos { block: id, offset: 5 })));
    }

    #[test]
    fn replace_in_block_clamps_to_text_and_char_boundaries() {
        // "你好" is 6 bytes; 4 and 5 are inside "好".
        let (mut core, id) = one_block("\u{4f60}\u{597d}");
        core.replace_in_block(id, 4..5, "x");
        assert_eq!(text(&core), "\u{4f60}x\u{597d}");
        // Past the end: appends.
        let (mut core, id) = one_block("ab");
        core.replace_in_block(id, 10..20, "\u{1f600}");
        assert_eq!(text(&core), "ab\u{1f600}");
        assert_eq!(core.sel.unwrap().caret.offset, 2 + 4);
        // A reversed range collapses to its end.
        let (mut core, id) = one_block("abc");
        core.replace_in_block(id, std::ops::Range { start: 2, end: 1 }, "Z");
        assert_eq!(text(&core), "aZbc");
    }

    #[test]
    fn replace_in_block_takes_the_marks_before_it() {
        let (mut core, id) = one_block("");
        let mut bold = Marks::default();
        bold.bold = true;
        core.doc.blocks[0].text.push("ab", bold.clone());
        core.replace_in_block(id, 2..2, "c");
        assert_eq!(core.doc.blocks[0].text.marks_at(3), bold);
        crate::text::tests::check_invariants(&core.doc.blocks[0].text);
    }

    #[test]
    fn replace_in_block_uses_pending_marks() {
        let (mut core, id) = one_block("ab");
        let mut italic = Marks::default();
        italic.italic = true;
        core.pending_marks = Some(italic.clone());
        core.replace_in_block(id, 2..2, "c");
        assert_eq!(core.doc.blocks[0].text.slice(2..3).spans().next().unwrap().1, &italic);
        assert!(core.pending_marks.is_none());
        // A code mark stays pending (see `sticky`).
        let mut code = Marks::default();
        code.code = true;
        core.pending_marks = Some(code.clone());
        core.replace_in_block(id, 3..3, "d");
        assert_eq!(core.pending_marks, Some(code));
    }

    #[test]
    fn a_whole_composition_undoes_in_one_step() {
        let (mut core, id) = one_block("x");
        // Pinyin "ni" → "你", slowly (no time window involved).
        core.replace_in_block(id, 1..1, "n");
        core.compose_in_block(id, 1..2, "ni");
        core.compose_in_block(id, 1..3, "\u{4f60}");
        assert_eq!(text(&core), "x\u{4f60}");
        core.undo();
        assert_eq!(text(&core), "x");
    }

    // ---- words and lines ----

    fn line(text: &str) -> (Core, BlockId) {
        let mut c = Core::empty();
        c.insert(text);
        let id = c.doc.blocks[0].id;
        (c, id)
    }

    #[test]
    fn backspace_deletes_a_whole_grapheme() {
        let (mut c, _) = line("a\u{1f44d}\u{1f3fd}");
        c.backspace();
        assert_eq!(c.doc.blocks[0].text.text, "a");
        let (mut c, id) = line("\u{1f1f3}\u{1f1f1}x");
        c.set_sel(Sel::caret(pos(id, 8)));
        c.backspace();
        assert_eq!(c.doc.blocks[0].text.text, "x");
        c.delete_forward();
        assert_eq!(c.doc.blocks[0].text.text, "");
    }

    #[test]
    fn delete_word_back_and_forward() {
        let (mut c, id) = line("caf\u{e9} au lait");
        c.delete_word_back();
        assert_eq!(c.doc.blocks[0].text.text, "caf\u{e9} au ");
        c.set_sel(Sel::caret(pos(id, 0)));
        c.delete_word_forward();
        assert_eq!(c.doc.blocks[0].text.text, " au ");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "caf\u{e9} au ");
        // At the block's start: ⌫'s merge.
        c.split();
        let b1 = c.doc.blocks[1].id;
        c.set_sel(Sel::caret(pos(b1, 0)));
        c.delete_word_back();
        assert_eq!(c.doc.blocks.len(), 1);
    }

    #[test]
    fn delete_back_to_is_one_step() {
        let (mut c, id) = line("hello world");
        c.delete_back_to(6);
        assert_eq!(c.doc.blocks[0].text.text, "hello ");
        assert_eq!(c.sel, Some(Sel::caret(pos(id, 6))));
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "hello world");
    }

    // ---- toggle_mark ----

    fn is_bold(m: &Marks) -> bool { m.bold }
    fn set_bold(m: &mut Marks, v: bool) { m.bold = v; }

    #[test]
    fn toggle_mark_adds_unless_all_have_it_then_removes() {
        let (mut c, id) = line("hello world");
        c.set_sel(Sel { anchor: pos(id, 0), caret: pos(id, 5) });
        c.toggle_mark(is_bold, set_bold);
        assert!(c.doc.blocks[0].text.all_marks(0..5, is_bold));
        // Partly bold (0..8): every character gets it.
        c.set_sel(Sel { anchor: pos(id, 8), caret: pos(id, 0) });
        c.toggle_mark(is_bold, set_bold);
        assert!(c.doc.blocks[0].text.all_marks(0..8, is_bold));
        // All bold: removed.
        c.toggle_mark(is_bold, set_bold);
        assert!(!c.doc.blocks[0].text.all_marks(0..1, is_bold));
        crate::text::tests::check_invariants(&c.doc.blocks[0].text);
        assert_eq!(c.doc.blocks[0].text.runs.len(), 1);
        // Each toggle is one undo step.
        c.undo();
        assert!(c.doc.blocks[0].text.all_marks(0..8, is_bold));
    }

    #[test]
    fn toggle_mark_across_blocks_skips_code() {
        let mut c = Core::empty();
        c.insert("one");
        c.split();
        c.insert("two");
        c.split();
        c.insert("three");
        c.doc.blocks[1].kind = BlockKind::Code { lang: None };
        let (b0, b2) = (c.doc.blocks[0].id, c.doc.blocks[2].id);
        c.set_sel(Sel { anchor: pos(b0, 1), caret: pos(b2, 2) });
        c.toggle_mark(is_bold, set_bold);
        let t = |i: usize| &c.doc.blocks[i].text;
        assert!(!t(0).all_marks(0..1, is_bold));
        assert!(t(0).all_marks(1..3, is_bold));
        assert!(!t(1).all_marks(0..3, |m| m.bold || m.code), "code block untouched");
        assert!(t(1).runs.iter().all(|r| !r.marks.bold));
        assert!(t(2).all_marks(0..2, is_bold));
        assert!(!t(2).all_marks(2..5, is_bold));
        // The code block doesn't count towards "all": toggling again removes.
        c.toggle_mark(is_bold, set_bold);
        assert!(c.doc.blocks[0].text.runs.iter().all(|r| !r.marks.bold));
    }

    #[test]
    fn has_mark_is_on_only_when_the_whole_selection_has_it() {
        let (mut c, id) = line("hello world");
        assert!(!c.has_mark(is_bold), "a caret");
        c.set_sel(Sel { anchor: pos(id, 0), caret: pos(id, 5) });
        assert!(!c.has_mark(is_bold));
        c.toggle_mark(is_bold, set_bold);
        assert!(c.has_mark(is_bold));
        c.set_sel(Sel { anchor: pos(id, 0), caret: pos(id, 8) });
        assert!(!c.has_mark(is_bold), "half bold");
    }

    #[test]
    fn set_link_marks_the_selection_keeps_it_and_undoes_in_one_step() {
        let (mut c, id) = line("see the docs here");
        let sel = Sel { anchor: pos(id, 8), caret: pos(id, 12) };
        c.set_sel(sel);
        c.set_link(Some(" https://example.com "));
        let t = &c.doc.blocks[0].text;
        assert!(t.all_marks(8..12, |m| m.link.as_deref() == Some("https://example.com")));
        assert!(t.all_marks(0..8, |m| m.link.is_none()) && t.all_marks(12..17, |m| m.link.is_none()));
        assert_eq!(c.sel, Some(sel), "the selection stays");
        crate::text::tests::check_invariants(t);
        // An empty address takes the link off.
        c.set_link(Some(""));
        assert!(c.doc.blocks[0].text.all_marks(0..17, |m| m.link.is_none()));
        c.undo();
        assert!(c.doc.blocks[0].text.all_marks(8..12, |m| m.link.is_some()), "one undo step each");
        c.undo();
        assert!(c.doc.blocks[0].text.all_marks(0..17, |m| m.link.is_none()));
        // On a caret: nothing.
        c.set_sel(Sel::caret(pos(id, 3)));
        c.set_link(Some("https://x"));
        assert!(c.doc.blocks[0].text.all_marks(0..17, |m| m.link.is_none()));
    }

    #[test]
    fn toggle_mark_on_a_caret_sets_pending_marks() {
        let (mut c, _) = line("ab");
        c.toggle_mark(is_bold, set_bold);
        c.insert("cd");
        assert!(c.doc.blocks[0].text.all_marks(2..4, is_bold));
        assert!(!c.doc.blocks[0].text.all_marks(0..2, is_bold));
        // Again on a caret inside bold: off for what's typed next.
        c.toggle_mark(is_bold, set_bold);
        c.insert("e");
        assert!(!c.doc.blocks[0].text.all_marks(4..5, is_bold));
        // And nothing to undo from the caret toggles themselves.
        assert!(c.pending_marks.is_none());
    }

    #[test]
    fn caret_code_mark_lasts_while_typing() {
        let (mut c, _) = line("a");
        c.toggle_mark(|m| m.code, |m, v| m.code = v);
        c.insert("b");
        c.insert("c");
        assert!(c.doc.blocks[0].text.all_marks(1..3, |m| m.code));
        c.move_left();
        assert!(c.pending_marks.is_none());
    }

    // ---- block kinds ----

    #[test]
    fn set_kind_and_toggle_todo() {
        let (mut c, _) = line("title");
        c.set_kind(BlockKind::Heading { level: 1 });
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Heading { level: 1 });
        assert_eq!(c.doc.blocks[0].text.text, "title");
        c.toggle_todo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Todo { done: false });
        c.toggle_todo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Todo { done: true });
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Todo { done: false });
        c.undo();
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Text);
    }

    #[test]
    fn set_kind_leaves_non_text_blocks() {
        let mut c = Core::empty();
        c.insert("a");
        c.split();
        c.insert("b");
        c.doc.blocks[1].kind = BlockKind::Audio { src: String::new(), duration_s: 0. };
        let (b0, b1) = (c.doc.blocks[0].id, c.doc.blocks[1].id);
        c.set_sel(Sel { anchor: pos(b0, 0), caret: pos(b1, 1) });
        c.set_kind(BlockKind::Bullet);
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Bullet);
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Audio { .. }));
    }

    // ---- dividers ----

    #[test]
    fn dashes_and_enter_make_a_divider() {
        let mut c = Core::empty();
        c.insert("-");
        c.insert("-");
        c.insert("-");
        c.split();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Divider);
        assert_eq!(c.doc.blocks[0].text.text, "");
        assert_eq!(c.sel.unwrap().caret.block, c.doc.blocks[1].id);
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Text);
    }

    #[test]
    fn backspace_and_delete_take_a_divider_out() {
        let mut c = Core::empty();
        c.insert("above");
        c.split();
        c.insert("---");
        c.split();
        c.insert("below");
        let (above, div, below) = (c.doc.blocks[0].id, c.doc.blocks[1].id, c.doc.blocks[2].id);
        // ⌫ at the start of the block after it.
        c.set_sel(Sel::caret(pos(below, 0)));
        c.backspace();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[1].text.text, "below");
        c.undo();
        // ⌫ with the caret on it: gone, caret at the end of "above".
        c.set_sel(Sel::caret(pos(div, 0)));
        c.backspace();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.sel, Some(Sel::caret(pos(above, 5))));
        c.undo();
        // ⌦ at the end of the block before it.
        c.set_sel(Sel::caret(pos(above, 5)));
        c.delete_forward();
        assert_eq!(c.doc.blocks.len(), 2);
        assert_eq!(c.doc.blocks[0].text.text, "above");
    }

    #[test]
    fn enter_and_typing_on_a_divider_add_a_paragraph_after_it() {
        let mut c = Core::empty();
        c.insert("---");
        c.split();
        let div = c.doc.blocks[0].id;
        c.set_sel(Sel::caret(pos(div, 0)));
        c.split();
        assert_eq!(c.doc.blocks.len(), 3);
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Divider);
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Text);
        c.set_sel(Sel::caret(pos(div, 0)));
        c.insert("x");
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Divider);
        assert_eq!(c.doc.blocks[0].text.text, "");
        assert_eq!(c.doc.blocks[1].text.text, "x");
    }
    // ---- pictures ----

    fn pic(name: &str) -> BlockKind {
        BlockKind::Image { src: format!("{name}.png"), alt: None, width: None }
    }

    /// Paragraphs `texts`, the caret at the end of block `at`.
    fn paras(texts: &[&str], at: usize) -> (Core, Vec<BlockId>) {
        core_with(texts.iter().map(|t| RichText::plain(*t)).collect(), at)
    }

    fn kinds(c: &Core) -> Vec<String> {
        c.doc
            .blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Image { src, .. } => src.clone(),
                _ => format!("'{}'", b.text.text),
            })
            .collect()
    }

    #[test]
    fn pictures_go_after_the_caret_block_in_one_undo_step() {
        let (mut c, _) = paras(&["one", "two"], 0);
        c.insert_blocks(vec![pic("a"), pic("b"), pic("c")]);
        assert_eq!(kinds(&c), ["'one'", "a.png", "b.png", "c.png", "'two'"]);
        // The caret in the paragraph after the last picture.
        assert_eq!(c.sel.unwrap().caret, Pos { block: c.doc.blocks[4].id, offset: 0 });
        c.undo();
        assert_eq!(kinds(&c), ["'one'", "'two'"]);
    }

    #[test]
    fn a_picture_replaces_an_empty_paragraph_and_gets_one_after_it() {
        let (mut c, _) = paras(&["one", ""], 1);
        c.insert_blocks(vec![pic("a")]);
        assert_eq!(kinds(&c), ["'one'", "a.png", "''"]);
        assert_eq!(c.sel.unwrap().caret.block, c.doc.blocks[2].id);
        // Dropped between two paragraphs.
        let (mut c, _) = paras(&["one", "two"], 0);
        c.insert_blocks_at(1, false, vec![pic("d")]);
        assert_eq!(kinds(&c), ["'one'", "d.png", "'two'"]);
    }

    #[test]
    fn clicking_a_checkbox_ticks_one_todo_without_moving_the_caret() {
        let (mut c, ids) = paras(&["buy milk", "call", "plain"], 2);
        c.doc.blocks[0].kind = BlockKind::Todo { done: false };
        c.doc.blocks[1].kind = BlockKind::Todo { done: true };
        let sel = c.sel;
        assert!(c.toggle_todo_at(ids[0]));
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Todo { done: true });
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Todo { done: true });
        assert_eq!(c.sel, sel);
        assert!(c.toggle_todo_at(ids[1]));
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Todo { done: false });
        // Not a to-do: nothing.
        assert!(!c.toggle_todo_at(ids[2]));
        c.undo();
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Todo { done: true });
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Todo { done: false });
        assert_eq!(c.sel, sel);
    }

    #[test]
    fn a_correction_is_its_own_undo_step() {
        let mut c = Core::new(Document::default());
        let id = c.append_block(BlockKind::Text);
        c.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
        c.insert("I hav a bike");
        c.replace_as_step(id, 2..5, "have");
        assert_eq!(c.doc.blocks[0].text.text, "I have a bike");
        assert_eq!(c.sel.unwrap().caret.offset, 6);
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "I hav a bike");
    }

    #[test]
    fn a_title_correction_undoes() {
        let mut c = Core::new(Document::default());
        c.doc.title = RichText::plain("Mijn feits");
        c.replace_in_title(5..10, "fiets");
        assert_eq!(c.doc.title.text, "Mijn fiets");
        c.undo();
        assert_eq!(c.doc.title.text, "Mijn feits");
    }

    #[test]
    fn shift_enter_breaks_the_line_inside_the_block() {
        let (mut c, ids) = paras(&["onetwo", "next"], 0);
        c.set_sel(Sel::caret(Pos { block: ids[0], offset: 3 }));
        c.line_break();
        assert_eq!(c.doc.blocks.len(), 2, "no new block");
        assert_eq!(c.doc.blocks[0].text.text, "one\ntwo");
        assert_eq!(c.sel, Some(Sel::caret(Pos { block: ids[0], offset: 4 })));
        c.insert("x");
        assert_eq!(c.doc.blocks[0].text.text, "one\nxtwo");
        // The typing and the break undo one at a time.
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "one\ntwo");
        c.undo();
        assert_eq!(c.doc.blocks[0].text.text, "onetwo");
        // In a list item it stays the item; in a heading it splits.
        c.doc.blocks[0].kind = BlockKind::Bullet;
        c.set_sel(Sel::caret(Pos { block: ids[0], offset: 3 }));
        c.line_break();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Bullet);
        assert_eq!(c.doc.blocks[0].text.text, "one\ntwo");
        c.doc.blocks[1].kind = BlockKind::Heading { level: 2 };
        c.set_sel(Sel::caret(Pos { block: ids[1], offset: 2 }));
        c.line_break();
        assert_eq!(c.doc.blocks.len(), 3);
        assert_eq!(c.doc.blocks[1].text.text, "ne");
    }

    #[test]
    fn a_code_block_language_changes_in_one_undo_step() {
        let (mut c, ids) = paras(&["fn x() {}", "text"], 1);
        c.doc.blocks[0].kind = BlockKind::Code { lang: Some("rust".into()) };
        assert!(c.set_code_lang(ids[0], Some("  python ")));
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Code { lang: Some("python".into()) });
        assert!(!c.set_code_lang(ids[0], Some("python")));
        // Empty: no language.
        assert!(c.set_code_lang(ids[0], Some("   ")));
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Code { lang: None });
        assert!(!c.set_code_lang(ids[1], Some("rust")), "not a code block");
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Code { lang: Some("python".into()) });
        c.undo();
        assert_eq!(c.doc.blocks[0].kind, BlockKind::Code { lang: Some("rust".into()) });
        assert_eq!(c.doc.blocks[0].text.text, "fn x() {}");
    }

    #[test]
    fn a_picture_width_is_one_undo_step() {
        let (mut c, _) = paras(&["one"], 0);
        c.insert_blocks(vec![pic("a")]);
        let id = c.doc.blocks[1].id;
        assert!(c.set_image_width(id, Some(240.)));
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Image { width: Some(w), .. } if w == 240.));
        // The same width again: nothing, no undo step.
        assert!(!c.set_image_width(id, Some(240.)));
        // Not a picture: nothing.
        assert!(!c.set_image_width(c.doc.blocks[0].id, Some(10.)));
        assert!(c.set_image_width(id, None));
        c.undo();
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Image { width: Some(w), .. } if w == 240.));
        c.undo();
        assert!(matches!(c.doc.blocks[1].kind, BlockKind::Image { width: None, .. }));
        assert_eq!(kinds(&c)[1], "a.png");
    }

    #[test]
    fn a_pictures_alt_text_is_one_undo_step_and_empty_is_none() {
        let (mut c, _) = paras(&["one"], 0);
        c.insert_blocks(vec![pic("a")]);
        let id = c.doc.blocks[1].id;
        let alt = |c: &Core| match &c.doc.blocks[1].kind {
            BlockKind::Image { alt, .. } => alt.clone(),
            _ => panic!(),
        };
        assert!(c.set_image_alt(id, "  A cat  "));
        assert_eq!(alt(&c).as_deref(), Some("A cat"));
        assert!(!c.set_image_alt(id, "A cat"), "the same: no undo step");
        assert!(!c.set_image_alt(c.doc.blocks[0].id, "x"), "not a picture");
        assert!(c.set_image_alt(id, "  "));
        assert_eq!(alt(&c), None, "empty removes it");
        c.undo();
        assert_eq!(alt(&c).as_deref(), Some("A cat"));
    }

    #[test]
    fn a_replaced_picture_keeps_its_alt_text_in_one_undo_step() {
        let (mut c, _) = paras(&["one"], 0);
        c.insert_blocks(vec![BlockKind::Image { src: "a.png".into(), alt: Some("A cat".into()), width: Some(400.) }]);
        let id = c.doc.blocks[1].id;
        assert!(c.set_image_src(id, "b.png".into(), Some(300.)));
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Image { src: "b.png".into(), alt: Some("A cat".into()), width: Some(300.) });
        // The same file and width: nothing, no undo step.
        assert!(!c.set_image_src(id, "b.png".into(), Some(300.)));
        // Not a picture: nothing.
        assert!(!c.set_image_src(c.doc.blocks[0].id, "b.png".into(), None));
        c.undo();
        assert_eq!(c.doc.blocks[1].kind, BlockKind::Image { src: "a.png".into(), alt: Some("A cat".into()), width: Some(400.) });
    }

    #[test]
    fn a_selected_picture_behaves_as_a_block() {
        let (mut c, _) = paras(&["one", "two"], 0);
        c.insert_blocks_at(1, false, vec![pic("a")]);
        let img = c.doc.blocks[1].id;
        let on_img = |c: &mut Core| c.set_sel(Sel::caret(Pos { block: img, offset: 0 }));
        // ⌫ deletes it, one undo step.
        on_img(&mut c);
        c.backspace();
        assert_eq!(kinds(&c), ["'one'", "'two'"]);
        c.undo();
        assert_eq!(kinds(&c), ["'one'", "a.png", "'two'"]);
        // ⌦ too.
        on_img(&mut c);
        c.delete_forward();
        assert_eq!(kinds(&c), ["'one'", "'two'"]);
        c.undo();
        // Enter: a paragraph after it.
        on_img(&mut c);
        c.split();
        assert_eq!(kinds(&c), ["'one'", "a.png", "''", "'two'"]);
        c.undo();
        // Typing: a paragraph after it with that character.
        on_img(&mut c);
        c.insert("x");
        assert_eq!(kinds(&c), ["'one'", "a.png", "'x'", "'two'"]);
        c.undo();
        // An input method's text never lands in it either.
        on_img(&mut c);
        c.replace_in_block(img, 0..0, "é");
        assert_eq!(kinds(&c), ["'one'", "a.png", "'é'", "'two'"]);
        c.undo();
        // ⌘C copies its Markdown.
        on_img(&mut c);
        assert_eq!(c.caret_block_source().as_deref(), Some("![](a.png)"));
    }

    #[test]
    fn deleting_a_selection_over_pictures_removes_them() {
        // From inside "one" to inside "two", over a picture.
        let (mut c, _) = paras(&["one", "two"], 0);
        c.insert_blocks_at(1, false, vec![pic("a")]);
        let (a, b) = (c.doc.blocks[0].id, c.doc.blocks[2].id);
        c.set_sel(Sel { anchor: Pos { block: a, offset: 1 }, caret: Pos { block: b, offset: 1 } });
        assert_eq!(c.selected_text(c.sel.unwrap()), "ne\n![](a.png)\nt");
        c.delete_selection();
        assert_eq!(kinds(&c), ["'owo'"]);
        // A selection that starts on a picture and ends in text.
        let (mut c, _) = paras(&["one", "two"], 0);
        c.insert_blocks_at(1, false, vec![pic("a")]);
        let (img, b) = (c.doc.blocks[1].id, c.doc.blocks[2].id);
        c.set_sel(Sel { anchor: Pos { block: img, offset: 0 }, caret: Pos { block: b, offset: 1 } });
        c.delete_selection();
        assert_eq!(kinds(&c), ["'one'", "'wo'"]);
        assert_eq!(c.sel.unwrap().caret, Pos { block: c.doc.blocks[1].id, offset: 0 });
        // From text to a picture at the end.
        let (mut c, _) = paras(&["one"], 0);
        c.insert_blocks_at(1, false, vec![pic("a"), pic("b")]);
        let (a, img) = (c.doc.blocks[0].id, c.doc.blocks[2].id);
        c.set_sel(Sel { anchor: Pos { block: a, offset: 2 }, caret: Pos { block: img, offset: 0 } });
        c.delete_selection();
        assert_eq!(kinds(&c), ["'on'", "''"]);
        // Only pictures: an empty paragraph where they were.
        let (mut c, _) = paras(&["one"], 0);
        c.insert_blocks_at(1, false, vec![pic("a"), pic("b")]);
        let (x, y) = (c.doc.blocks[1].id, c.doc.blocks[2].id);
        c.set_sel(Sel { anchor: Pos { block: x, offset: 0 }, caret: Pos { block: y, offset: 0 } });
        c.delete_selection();
        assert_eq!(kinds(&c), ["'one'", "''", "''"]);
        c.undo();
        assert_eq!(kinds(&c), ["'one'", "a.png", "b.png", "''"]);
    }
}


/// What `pending_marks` becomes after text was typed with it: a code mark
/// lasts until the caret moves (typing at a code span's end would
/// otherwise drop it after the first character); other marks carry on by
/// themselves through `marks_at`.
fn sticky(pending: Option<Marks>) -> Option<Marks> {
    pending.filter(|m| m.code)
}

/// Kinds that are text: the ones ⌘⌥1 and ⌘↩ may turn into one another.
fn is_text_kind(k: &BlockKind) -> bool {
    matches!(
        k,
        BlockKind::Text
            | BlockKind::Heading { .. }
            | BlockKind::Bullet
            | BlockKind::Ordered
            | BlockKind::Todo { .. }
            | BlockKind::Quote
            | BlockKind::Callout
            | BlockKind::Code { .. }
    )
}

/// The start of a code block as Markdown writes it, three backticks and at
/// most one word: that word, the language. `None` for any other text.
fn fence(text: &str) -> Option<Option<String>> {
    let lang = text.strip_prefix("```")?.trim();
    if lang.contains(|c: char| c == '`' || c.is_whitespace()) {
        return None;
    }
    Some(Some(lang.to_string()).filter(|l| !l.is_empty()))
}

/// Blocks whose text takes ⌘B and friends: text kinds but code.
fn takes_marks(k: &BlockKind) -> bool {
    is_text_kind(k) && !matches!(k, BlockKind::Code { .. })
}

#[cfg(test)]
#[path = "code_enter_tests.rs"]
mod code_enter_tests;
#[cfg(test)]
#[path = "list_return_tests.rs"]
mod list_return_tests;

#[cfg(test)]
#[path = "return_at_start_tests.rs"]
mod return_at_start_tests;

#[cfg(test)]
#[path = "paste_plain_tests.rs"]
mod paste_plain_tests;

/// The kind Return makes after a block of `kind`: a list goes on (a to-do
/// unticked); after anything else, a paragraph.
fn after_return(kind: &BlockKind) -> BlockKind {
    match kind {
        BlockKind::Bullet => BlockKind::Bullet,
        BlockKind::Ordered => BlockKind::Ordered,
        BlockKind::Todo { .. } => BlockKind::Todo { done: false },
        _ => BlockKind::Text,
    }
}

#[cfg(test)]
#[path = "typed_markers_more_tests.rs"]
mod typed_markers_more_tests;
