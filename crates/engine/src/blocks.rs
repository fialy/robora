//! Editing a note one block at a time (the phone's editor).
//!
//! A block is shown and edited as its own Markdown: its text and kind, not
//! its place (its list depth and its children stay where they are). Every
//! change is one save of the note through the store, so sync records one
//! `NoteBodySet` made over the note's version, and the edited block keeps
//! its id (the three-way merge then sees an edit, not a delete and an add).
//!
//! Lists nest by `depth` (a bullet's items are the blocks after it that
//! are deeper); quotes, callouts and columns hold `children`. A block's
//! nested items move with it when it's indented or outdented, and take its
//! place when it's deleted.
//!
//! Pictures, tables and blocks whose own Markdown doesn't read back the
//! same are shown, never rewritten from here (`NotEditable`).

use crate::{Engine, EngineError, State, ids};
use learning_skills_core::block::random_block_id;
use learning_skills_core::format::markdown::{from_markdown, to_markdown};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

/// What the block-kind menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BlockKindChoice {
    Paragraph,
    Heading { level: u8 },
    Bullet,
    Numbered,
    Todo,
    Quote,
    Code,
}

/// What Return did (`Engine::split_block`): the block the caret is in and
/// its offset there (UTF-16 units), and every block made or changed, the
/// caret's first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDone {
    pub caret_block: u64,
    pub caret: u32,
    pub changed: Vec<u64>,
}

/// What Backspace at a block's start did (`Engine::backspace_at_start`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackspaceDone {
    /// A heading, list item, todo, quote or code block became a paragraph.
    ToText,
    /// It joined the block above, `into`.
    Joined { into: u64 },
    /// The divider or picture above it went.
    RemovedPrevious,
    /// Nothing changed (the first block, or text under code).
    Nothing,
}

/// The block alone, as Markdown: no list indentation, no children, no
/// trailing newline.
pub(crate) fn own_markdown(b: &Block) -> String {
    let mut c = b.clone();
    c.children.clear();
    c.depth = 0;
    let doc = Document { blocks: vec![c], ..Default::default() };
    to_markdown(&doc).trim_end_matches('\n').to_string()
}

/// The phone may rewrite this block from its Markdown: not a picture, a
/// table, a file, a clip or columns, and its Markdown reads back as it.
/// Only a rewrite from Markdown (`set_block_markdown`) gates on this. A
/// step that keeps the runs as they are (split, join, Backspace at the
/// start, a kind change) gates on `runs_editable`: Markdown trims a
/// block's leading and trailing space, and those steps never go through it.
pub(crate) fn editable(b: &Block) -> bool {
    if fixed(&b.kind) {
        return false;
    }
    // An empty paragraph is Markdown's nothing: a new block to type in.
    if b.kind == BlockKind::Text && b.text.is_empty() && b.anchor.is_none() {
        return true;
    }
    let mut alone = b.clone();
    alone.children.clear();
    alone.depth = 0;
    ids::normalized(&from_markdown(&own_markdown(b))) == ids::normalized(std::slice::from_ref(&alone))
}

/// What `BlockView.editable` tells the phone: it may open this block.
/// True when a rewrite from Markdown is safe (`editable`), or when the
/// phone edits this kind as runs and nothing in it is Mac-only
/// (`runs_editable`), so a line with an edge space opens too.
pub(crate) fn shown_editable(b: &Block) -> bool {
    editable(b) || (runs_editable(b) && edits_as_runs(&b.kind))
}

/// The kinds the phone edits as runs: the same list as the phone's
/// `EditSession.editsAsRuns` (paragraph, bullet, numbered, to-do, heading,
/// quote). Code and the rest are edited as Markdown there.
fn edits_as_runs(k: &BlockKind) -> bool {
    matches!(
        k,
        BlockKind::Text | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Heading { .. } | BlockKind::Quote
    )
}

/// Two pieces of Markdown that read as the same blocks ("* a" and "- a").
/// Shown, never rewritten from the phone.
fn fixed(k: &BlockKind) -> bool {
    matches!(k, BlockKind::Image { .. } | BlockKind::Table(_) | BlockKind::File { .. } | BlockKind::Audio { .. } | BlockKind::Columns)
}

fn same(a: &str, b: &str) -> bool {
    ids::normalized(&from_markdown(a)) == ids::normalized(&from_markdown(b))
}

fn is_list_kind(k: &BlockKind) -> bool {
    matches!(k, BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Text)
}

/// Text blocks one can join (Backspace at the start).
fn joinable(k: &BlockKind) -> bool {
    matches!(
        k,
        BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Quote
    )
}

fn not_editable() -> EngineError {
    EngineError::NotEditable { reason: "Edit this on the Mac".into() }
}

/// Where block `id` is: indexes from the top level down through children.
fn find(blocks: &[Block], id: u64) -> Option<Vec<usize>> {
    for (i, b) in blocks.iter().enumerate() {
        if b.id.0 == id {
            return Some(vec![i]);
        }
        if let Some(mut p) = find(&b.children, id) {
            p.insert(0, i);
            return Some(p);
        }
    }
    None
}

/// The list holding the block at `path`, and its index there.
fn list_of<'a>(blocks: &'a mut Vec<Block>, path: &[usize]) -> (&'a mut Vec<Block>, usize) {
    let (last, parents) = path.split_last().expect("a path");
    let mut list = blocks;
    for &i in parents {
        list = &mut list[i].children;
    }
    (list, *last)
}

/// One block a level deeper (or shallower), with its nested items: a list
/// item with room under the row before it, none of its nested items at the
/// deepest level; out, any block not at the top. Whether it moved.
fn indent_one(blocks: &mut [Block], id: u64, deeper: bool) -> Result<bool, EngineError> {
    let path = find(blocks, id).ok_or(EngineError::NotFound)?;
    let (list, i) = list_of_slice(blocks, &path);
    let b = &list[i];
    let n = subtree(list, i);
    // The whole subtree moves: its deepest item must stay within the limit.
    let deepest = list[i..=i + n].iter().map(|b| b.depth).max().unwrap_or(b.depth);
    let can = if deeper {
        is_list_kind(&b.kind) && i > 0 && b.depth <= list[i - 1].depth && deepest < learning_skills_core::block::MAX_INDENT_DEPTH
    } else {
        b.depth > 0
    };
    if !can {
        return Ok(false);
    }
    for b in &mut list[i..=i + n] {
        if deeper {
            b.depth += 1;
        } else {
            b.depth -= 1;
        }
    }
    Ok(true)
}

/// `list_of` for a slice of blocks.
fn list_of_slice<'a>(blocks: &'a mut [Block], path: &[usize]) -> (&'a mut [Block], usize) {
    let (last, parents) = path.split_last().expect("a path");
    let mut list = blocks;
    for &i in parents {
        list = &mut list[i].children;
    }
    (list, *last)
}

/// How many blocks after `i` are nested under it (deeper, in a row).
fn subtree(list: &[Block], i: usize) -> usize {
    let d = list[i].depth;
    list[i + 1..].iter().take_while(|b| b.depth > d).count()
}

/// From `i` on: no block more than one deeper than the one before it (the
/// first at depth 0), so the list is still Markdown. Only lowers depths.
fn clamp_from(list: &mut [Block], i: usize) {
    for j in i..list.len() {
        let max = if j == 0 { 0 } else { list[j - 1].depth + 1 };
        if list[j].depth > max {
            list[j].depth = max;
        } else if j > i {
            break;
        }
    }
}

/// Remove the block at `i`: its nested items move up one level into its
/// place.
fn remove_at(list: &mut Vec<Block>, i: usize) -> Block {
    let n = subtree(list, i);
    for b in &mut list[i + 1..=i + n] {
        b.depth -= 1;
    }
    let b = list.remove(i);
    clamp_from(list, i);
    b
}

/// Parsed blocks with fresh ids (children included).
fn fresh(mut blocks: Vec<Block>) -> Vec<Block> {
    fn walk(bs: &mut [Block]) {
        for b in bs {
            b.id = BlockId(random_block_id());
            walk(&mut b.children);
        }
    }
    walk(&mut blocks);
    blocks
}

impl Engine {
    /// Change note `uid`'s blocks with `f`; saved (dirty, `modified_at`,
    /// one recorded change) only if they changed.
    fn edit_blocks<T>(&self, uid: &str, f: impl FnOnce(&mut State, &mut Vec<Block>) -> Result<T, EngineError>) -> Result<T, EngineError> {
        self.with(|s| {
            let id = s.id(uid)?;
            let mut blocks = s.lib.get(id).ok_or(EngineError::NotFound)?.blocks.clone();
            let out = f(s, &mut blocks)?;
            // Compared first: `get_mut` counts the note as changed, and an
            // edit that changes nothing must leave nothing unsaved.
            if s.lib.get(id).is_some_and(|doc| doc.blocks != blocks) {
                let doc = s.lib.get_mut(id).ok_or(EngineError::NotFound)?;
                doc.blocks = blocks;
                doc.modified_at = learning_skills_store::now();
                s.lib.mark_dirty(id);
                s.save()?;
            }
            Ok(out)
        })
    }

    pub(crate) fn read_block<T>(&self, uid: &str, block_id: u64, f: impl FnOnce(&Block) -> T) -> Result<T, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(uid)?).ok_or(EngineError::NotFound)?;
            let path = find(&doc.blocks, block_id).ok_or(EngineError::NotFound)?;
            let mut b = &doc.blocks[path[0]];
            for &i in &path[1..] {
                b = &b.children[i];
            }
            Ok(f(b))
        })
    }
}

impl Engine {
    /// Block `block_id` alone as Markdown (without its children or its
    /// list indentation).
    pub fn block_markdown(&self, uid: String, block_id: u64) -> Result<String, EngineError> {
        self.read_block(&uid, block_id, own_markdown)
    }

    /// The phone can edit this block (not a picture or table, and its
    /// Markdown reads back the same).
    pub fn can_edit_block(&self, uid: String, block_id: u64) -> Result<bool, EngineError> {
        self.read_block(&uid, block_id, editable)
    }

    /// Replace block `block_id` with the blocks `md` reads as. The first
    /// keeps the id, its place and its children; the rest get new ids.
    /// Empty `md` deletes the block (an only block is emptied instead).
    /// `base`: the block's Markdown when editing started. If a sync has
    /// changed it since, and `md` differs too, `md` is kept and the other
    /// version goes right below, marked "↳ also edited on <device>: ".
    /// The ids of the blocks it's now.
    pub fn set_block_markdown(&self, uid: String, block_id: u64, md: String, base: Option<String>) -> Result<Vec<u64>, EngineError> {
        crate::capped_markdown(&md)?;
        crate::capped_markdown(base.as_deref().unwrap_or_default())?;
        self.edit_blocks(&uid, |s, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let only = blocks.len() == 1 && path.len() == 1;
            let (list, i) = list_of(blocks, &path);
            let old = list[i].clone();
            if !editable(&old) {
                return Err(not_editable());
            }
            let current = own_markdown(&old);
            // Nothing new (Markdown can't hold a trailing space, say): the
            // block is left exactly as stored.
            if same(&md, &current) {
                return Ok(vec![block_id]);
            }
            // A sync changed it underneath: who's typed over what.
            let theirs = match &base {
                Some(base) if !same(base, &current) => {
                    if same(&md, base) || same(&md, &current) {
                        return Ok(vec![block_id]);
                    }
                    Some(old.clone())
                }
                _ => None,
            };
            let parsed = from_markdown(&md);
            if parsed.is_empty() {
                if only {
                    let b = &mut list[i];
                    b.kind = BlockKind::Text;
                    b.text = RichText::default();
                    b.depth = 0;
                    return Ok(vec![block_id]);
                }
                remove_at(list, i);
                return Ok(Vec::new());
            }
            let mut new = fresh(parsed);
            for b in &mut new {
                b.depth = old.depth.saturating_add(b.depth);
            }
            let first = &mut new[0];
            first.id = old.id;
            first.folded = old.folded;
            first.children.extend(old.children.iter().cloned());
            if let Some(theirs) = theirs {
                let device = s.last_editor.get(&uid).cloned().unwrap_or_else(|| "another device".into());
                let mut text = RichText::plain(format!("↳ also edited on {device}: "));
                text.append(&theirs.text);
                let mut twin = Block::new(BlockId(random_block_id()), theirs.kind.clone());
                twin.text = text;
                twin.depth = theirs.depth;
                new.push(twin);
            }
            let ids: Vec<u64> = new.iter().map(|b| b.id.0).collect();
            list.splice(i..=i, new);
            clamp_from(list, i);
            Ok(ids)
        })
    }

    /// A new block from `md` right after block `after` (at its list
    /// depth), or first when `None`. Empty `md`: an empty paragraph. Its id.
    pub fn insert_block_after(&self, uid: String, after: Option<u64>, md: String) -> Result<u64, EngineError> {
        crate::capped_markdown(&md)?;
        self.edit_blocks(&uid, |_, blocks| {
            let mut new = fresh(from_markdown(&md));
            if new.is_empty() {
                new.push(Block::new(BlockId(random_block_id()), BlockKind::Text));
            }
            let id = new[0].id.0;
            match after {
                None => {
                    blocks.splice(0..0, new);
                    clamp_from(blocks, 0);
                }
                Some(after) => {
                    let path = find(blocks, after).ok_or(EngineError::NotFound)?;
                    let (list, i) = list_of(blocks, &path);
                    let depth = list[i].depth;
                    for b in &mut new {
                        if is_list_kind(&b.kind) {
                            b.depth = depth.saturating_add(b.depth);
                        }
                    }
                    let at = i + 1;
                    let n = new.len();
                    list.splice(at..at, new);
                    clamp_from(list, at);
                    clamp_from(list, at + n);
                }
            }
            Ok(id)
        })
    }

    /// Delete block `block_id` (with its children; its nested list items
    /// move up into its place). The note keeps one (empty) paragraph. For
    /// a delete at once, chosen in that moment; one that waits (Undo) is
    /// `delete_blocks`, with what was seen.
    pub fn delete_block(&self, uid: String, block_id: u64) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| delete_one(blocks, block_id))
    }

    /// Tick or untick a todo.
    pub fn set_todo_done(&self, uid: String, block_id: u64, done: bool) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let (list, i) = list_of(blocks, &path);
            match &mut list[i].kind {
                BlockKind::Todo { done: d } => {
                    *d = done;
                    Ok(())
                }
                _ => Err(EngineError::Other { message: "not a todo".into() }),
            }
        })
    }

    /// Another kind, the text kept (the toolbar's block-kind menu, and
    /// Return on an empty list item).
    pub fn set_block_kind(&self, uid: String, block_id: u64, kind: BlockKindChoice) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| set_kind_one(blocks, block_id, kind))
    }

    /// Backspace at the start of a block: its text goes onto the end of
    /// the block above (both text blocks), and it's gone. The id of the
    /// block above.
    pub fn join_with_previous(&self, uid: String, block_id: u64) -> Result<u64, EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let (list, i) = list_of(blocks, &path);
            if !runs_editable(&list[i]) || !joinable(&list[i].kind) {
                return Err(not_editable());
            }
            if i == 0 {
                return Err(EngineError::Other { message: "nothing above to join".into() });
            }
            if !runs_editable(&list[i - 1]) || !joinable(&list[i - 1].kind) {
                return Err(EngineError::Other { message: "the block above isn't text".into() });
            }
            let cur = list.remove(i);
            let prev = &mut list[i - 1];
            prev.text.append(&cur.text);
            prev.children.extend(cur.children);
            clamp_from(list, i);
            Ok(list[i - 1].id.0)
        })
    }

    /// Backspace at the very start of block `block_id`, by the editors'
    /// one rule (`learning_skills_core::block::backspace_at_start`, as on
    /// the Mac): a heading, list item, todo, quote or code block becomes a
    /// paragraph, its text kept; a paragraph joins the text block above
    /// (an emptied one also goes from under code); the divider or picture
    /// just above goes. `cleared`: the open field holds no text after the
    /// block's marker, which the app doesn't save on its own: it's
    /// emptied first. Nothing is written when nothing changes.
    pub fn backspace_at_start(&self, uid: String, block_id: u64, cleared: bool) -> Result<BackspaceDone, EngineError> {
        use learning_skills_core::block::{StartBackspace, backspace_at_start};
        self.edit_blocks(&uid, |_, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let (list, i) = list_of(blocks, &path);
            if !runs_editable(&list[i]) {
                return Err(not_editable());
            }
            if cleared {
                list[i].text = RichText::default();
            }
            let previous = i.checked_sub(1).map(|p| &list[p].kind);
            Ok(match backspace_at_start(&list[i].kind, previous) {
                StartBackspace::RemovePrevious => {
                    if list[i - 1].text.is_empty() {
                        remove_at(list, i - 1);
                    } else {
                        learning_skills_core::block::remove_atomic(list, i - 1);
                    }
                    clamp_from(list, i - 1);
                    BackspaceDone::RemovedPrevious
                }
                // Only the kind changes; a nested item keeps its depth, an
                // indented paragraph now (as on the Mac).
                StartBackspace::ToText => {
                    list[i].kind = BlockKind::Text;
                    BackspaceDone::ToText
                }
                // The first block stays (emptied, if `cleared`).
                StartBackspace::Nothing => BackspaceDone::Nothing,
                StartBackspace::Join => {
                    let into = list[i - 1].id.0;
                    let prev_text = runs_editable(&list[i - 1]) && joinable(&list[i - 1].kind);
                    let empty = list[i].text.text.is_empty() && list[i].children.is_empty();
                    if !prev_text && !empty {
                        return Ok(BackspaceDone::Nothing);
                    }
                    let cur = list.remove(i);
                    if prev_text {
                        let prev = &mut list[i - 1];
                        prev.text.append(&cur.text);
                        prev.children.extend(cur.children);
                    }
                    clamp_from(list, i);
                    BackspaceDone::Joined { into }
                }
            })
        })
    }

    /// Return in block `block_id` over `start..end` (UTF-16 units, as the
    /// phone's field counts; a caret when equal, a selection replaced
    /// first; clamped to the text), as on the Mac: core's `split` on the
    /// stored block among its siblings, one change. A list item goes on at
    /// its depth, an empty one moves up a level or leaves the list, a
    /// heading or quote goes on as a paragraph, Return at the start of a
    /// block with words opens an empty one above it (the words keep their
    /// id, kind and tick), and code gets a new line. New blocks get random
    /// ids; every other block stays as stored. The text is the stored one:
    /// the phone saves its field first (`set_block_runs`).
    pub fn split_block(&self, uid: String, block_id: u64, start: u32, end: u32) -> Result<SplitDone, EngineError> {
        use crate::block_edit::{byte_at, units};
        use learning_skills_core::{Core, Document, Pos, Sel};
        self.edit_blocks(&uid, |_, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let (list, i) = list_of(blocks, &path);
            if !runs_editable(&list[i]) {
                return Err(not_editable());
            }
            let id = BlockId(block_id);
            let text = &list[i].text.text;
            let at = |u: u32| Pos { block: id, offset: byte_at(text, u) };
            let mut core = Core::new(Document { blocks: list.clone(), ..Document::default() });
            core.set_sel(Sel { anchor: at(start), caret: at(end) });
            core.split();
            let caret = core.sel.map(|s| s.caret).unwrap_or(Pos { block: id, offset: 0 });
            // Only the split block and what the split made come from core
            // (its editor gives table cells ids of its own); the rest as
            // stored.
            let before: std::collections::HashMap<BlockId, &Block> = list.iter().map(|b| (b.id, b)).collect();
            let mut changed = vec![caret.block.0];
            let after: Vec<Block> = core
                .doc
                .blocks
                .into_iter()
                .map(|b| match before.get(&b.id) {
                    Some(old) if b.id != id => (*old).clone(),
                    old => {
                        if old.is_none_or(|o| **o != b) && !changed.contains(&b.id.0) {
                            changed.push(b.id.0);
                        }
                        b
                    }
                })
                .collect();
            let caret_units = after.iter().find(|b| b.id == caret.block).map_or(0, |b| units(&b.text.text, caret.offset));
            *list = after;
            Ok(SplitDone { caret_block: caret.block.0, caret: caret_units, changed })
        })
    }

    /// One level deeper, with its nested items: list items and paragraphs
    /// only, and no deeper than one under the block above.
    pub fn indent_block(&self, uid: String, block_id: u64) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| indent_one(blocks, block_id, true).map(|_| ()))
    }

    /// One level out, with its nested items.
    pub fn outdent_block(&self, uid: String, block_id: u64) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| indent_one(blocks, block_id, false).map(|_| ()))
    }

    /// Move block `block_id` (with its children) to just before block
    /// `before`, or to the end when `None`.
    pub fn move_block(&self, uid: String, block_id: u64, before: Option<u64>) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| move_one(blocks, block_id, before))
    }
}

/// The phone may edit this block as runs: not a picture, table, file, clip
/// or columns, and nothing in it underlined, coloured or embedded (the
/// Mac's marks runs can't hold). No Markdown is involved, so text with
/// no Markdown form (an italic run starting with a space) is fine.
fn runs_editable(b: &Block) -> bool {
    !fixed(&b.kind) && b.text.runs.iter().all(|r| !r.marks.underline && r.marks.color.is_none() && r.marks.inline.is_none())
}

/// Runs as core's rich text: empty runs dropped, equal neighbours joined,
/// so the same text split another way gives the same value.
pub(crate) fn rich_of(runs: &[crate::Run]) -> RichText {
    let mut out = RichText::default();
    for r in runs.iter().filter(|r| !r.text.is_empty()) {
        let marks = learning_skills_core::Marks {
            bold: r.bold,
            italic: r.italic,
            code: r.code,
            strike: r.strike,
            link: r.link.clone(),
            ..Default::default()
        };
        out.text.push_str(&r.text);
        match out.runs.last_mut() {
            Some(last) if last.marks == marks => last.len += r.text.len(),
            _ => out.runs.push(learning_skills_core::Run { len: r.text.len(), marks }),
        }
    }
    out
}

/// The block's text as `rich_of` would give it, to compare with runs.
fn canonical(t: &RichText) -> RichText {
    rich_of(&crate::runs_of(t))
}

/// `text` without the spaces at its end: a paragraph saved mid-word
/// ("and ", then a pause) is stored as the Markdown path would store it,
/// so it stays a block Markdown holds (`lossless`) and every Markdown
/// write to it is still taken. The field keeps the space it typed.
/// Not a code or link run's (code `a ` keeps its space), and runs Markdown
/// can't write otherwise are kept as they are.
fn without_trailing_spaces(text: RichText) -> RichText {
    let mut runs = crate::runs_of(&text);
    while let Some(last) = runs.last_mut() {
        // Code and a link keep their text, spaces and all: Markdown holds
        // `a ` and [a ](…). Bold, italic and strike don't: their writer
        // puts the space after the mark, where it's trailing again.
        if last.code || last.link.is_some() {
            break;
        }
        let kept = last.text.trim_end_matches([' ', '\t']).len();
        last.text.truncate(kept);
        if !last.text.is_empty() {
            break;
        }
        runs.pop();
    }
    rich_of(&runs)
}

impl Engine {
    /// Block `block_id`'s own text as runs: without its kind's marker
    /// (`- `, `# `), its list indentation or its children.
    pub fn block_runs(&self, uid: String, block_id: u64) -> Result<Vec<crate::Run>, EngineError> {
        self.read_block(&uid, block_id, |b| {
            if !runs_editable(b) {
                return Err(not_editable());
            }
            Ok(crate::runs_of(&b.text))
        })?
    }

    /// Block `block_id`'s text from `runs`; its id, kind, place and
    /// children stay. Empty runs empty it (it isn't deleted: Backspace
    /// does that). `base`: its runs when editing started. If a sync has
    /// changed it since, and `runs` differ too, `runs` are kept and the
    /// other version goes right below, marked "↳ also edited on
    /// <device>: ", as with `set_block_markdown`. The ids of the blocks
    /// it's now.
    pub fn set_block_runs(&self, uid: String, block_id: u64, runs: Vec<crate::Run>, base: Option<Vec<crate::Run>>) -> Result<Vec<u64>, EngineError> {
        self.set_block_runs_and_kind(uid, block_id, runs, base, None)
    }

    /// `set_block_runs`, and with `kind` = (the kind opened, ours) the
    /// block becomes our kind in the same change (a marker typed in the
    /// phone's field, `save_block_edit`). A sync that changed the kind
    /// meanwhile to another one is a clash, as words are: ours stays, and
    /// theirs (its kind and text) is kept below as "↳ also edited on …".
    pub(crate) fn set_block_runs_and_kind(
        &self,
        uid: String,
        block_id: u64,
        runs: Vec<crate::Run>,
        base: Option<Vec<crate::Run>>,
        kind: Option<(BlockKind, BlockKind)>,
    ) -> Result<Vec<u64>, EngineError> {
        crate::capped_runs(&runs)?;
        crate::capped_runs(base.as_deref().unwrap_or_default())?;
        self.edit_blocks(&uid, |s, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            let (list, i) = list_of(blocks, &path);
            let old = list[i].clone();
            if !runs_editable(&old) {
                return Err(not_editable());
            }
            crate::checked_links(&runs, &old.text)?;
            let ours = without_trailing_spaces(rich_of(&runs));
            let current = canonical(&old.text);
            let kind_clash = kind.as_ref().is_some_and(|(opened, k)| old.kind != *opened && old.kind != *k);
            if let Some((_, k)) = kind {
                list[i].kind = k;
            }
            // Nothing new: the block is left exactly as stored.
            if ours == current && !kind_clash {
                return Ok(vec![block_id]);
            }
            // A sync changed it underneath: who's typed over what.
            let theirs = match base.as_deref().map(|b| without_trailing_spaces(rich_of(b))) {
                _ if kind_clash => Some(old.clone()),
                Some(base) if base != current => {
                    if ours == base {
                        return Ok(vec![block_id]);
                    }
                    Some(old.clone())
                }
                _ => None,
            };
            list[i].text = ours;
            let mut ids = vec![block_id];
            if let Some(theirs) = theirs {
                let device = s.last_editor.get(&uid).cloned().unwrap_or_else(|| "another device".into());
                let mut text = RichText::plain(format!("↳ also edited on {device}: "));
                text.append(&theirs.text);
                let mut twin = Block::new(BlockId(random_block_id()), theirs.kind.clone());
                twin.text = text;
                twin.depth = theirs.depth;
                ids.push(twin.id.0);
                list.insert(i + 1, twin);
            }
            Ok(ids)
        })
    }
}

/// Move block `block_id` as `move_block` does.
fn move_one(blocks: &mut Vec<Block>, block_id: u64, before: Option<u64>) -> Result<(), EngineError> {
    if before == Some(block_id) {
        return Ok(());
    }
    let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
    if let Some(b) = before {
        find(blocks, b).ok_or(EngineError::NotFound)?;
    }
    // The block and its nested items (a list item's deeper rows), as one.
    let moved: Vec<Block> = {
        let (list, i) = list_of(blocks, &path);
        let n = subtree(list, i);
        // Before one of its own nested items: nowhere to go.
        if let Some(b) = before
            && list[i + 1..=i + n].iter().any(|c| c.id.0 == b)
        {
            return Ok(());
        }
        let group: Vec<Block> = list.drain(i..=i + n).collect();
        clamp_from(list, i);
        group
    };
    let (list, i) = match before {
        None => {
            let n = blocks.len();
            (blocks, n)
        }
        Some(b) => {
            let to = find(blocks, b).ok_or(EngineError::NotFound)?;
            list_of(blocks, &to)
        }
    };
    let n = moved.len();
    list.splice(i..i, moved);
    clamp_from(list, i);
    // The rows after keep their own shape against the group's last row.
    if i + n < list.len() {
        clamp_from(list, i + n);
    }
    Ok(())
}

/// Change block `block_id`'s kind as `set_block_kind` does.
fn set_kind_one(blocks: &mut Vec<Block>, block_id: u64, kind: BlockKindChoice) -> Result<(), EngineError> {
    let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
    let (list, i) = list_of(blocks, &path);
    if !runs_editable(&list[i]) {
        return Err(not_editable());
    }
    let b = &mut list[i];
    b.kind = match kind {
        BlockKindChoice::Paragraph => BlockKind::Text,
        BlockKindChoice::Heading { level } => BlockKind::Heading { level: level.clamp(1, 6) },
        BlockKindChoice::Bullet => BlockKind::Bullet,
        BlockKindChoice::Numbered => BlockKind::Ordered,
        BlockKindChoice::Todo => BlockKind::Todo { done: matches!(b.kind, BlockKind::Todo { done: true }) },
        BlockKindChoice::Quote => BlockKind::Quote,
        BlockKindChoice::Code => {
            let lang = if let BlockKind::Code { lang } = &b.kind { lang.clone() } else { None };
            // Code is plain text: the marks go.
            b.text = RichText::plain(b.text.text.clone());
            BlockKind::Code { lang }
        }
    };
    if !is_list_kind(&b.kind) {
        b.depth = 0;
    }
    clamp_from(list, i);
    Ok(())
}

/// Delete block `block_id` as `delete_block` does.
fn delete_one(blocks: &mut Vec<Block>, block_id: u64) -> Result<(), EngineError> {
    let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
    if blocks.len() == 1 && path.len() == 1 {
        let b = &mut blocks[0];
        b.kind = BlockKind::Text;
        b.text = RichText::default();
        b.children.clear();
        b.depth = 0;
        return Ok(());
    }
    let (list, i) = list_of(blocks, &path);
    remove_at(list, i);
    Ok(())
}

/// A block as `delete_blocks` saw it: its id and its fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenBlock {
    pub id: u64,
    pub fingerprint: String,
}

/// What a block is, ids and folding aside: a hash of its normalized form
/// (children included). Only compared within a few seconds, in one app:
/// never stored or synced, so its form can change between versions.
fn fingerprint(b: &Block) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}", ids::normalized(std::slice::from_ref(b))).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The places of `ids` in note order, each once (`NotFound` if one isn't
/// in the note).
fn places(blocks: &[Block], ids: &[u64]) -> Result<Vec<Vec<usize>>, EngineError> {
    let mut ps = ids.iter().map(|&id| find(blocks, id).ok_or(EngineError::NotFound)).collect::<Result<Vec<_>, _>>()?;
    ps.sort();
    ps.dedup();
    Ok(ps)
}

fn block_at<'a>(blocks: &'a [Block], path: &[usize]) -> &'a Block {
    let mut b = &blocks[path[0]];
    for &i in &path[1..] {
        b = &b.children[i];
    }
    b
}

/// `ids` in note order, each once.
/// Block `id` is nested (by depth) under another of `ids`.
fn under_one_of(blocks: &[Block], id: u64, ids: &[u64]) -> bool {
    let Some(path) = find(blocks, id) else { return false };
    let (last, parents) = path.split_last().expect("a path");
    let mut list = blocks;
    for &p in parents {
        list = &list[p].children;
    }
    let d = list[*last].depth;
    // Up from it: the nearest shallower row is its parent item, then that
    // one's, and so on.
    let mut depth = d;
    for b in list[..*last].iter().rev() {
        if b.depth < depth {
            if ids.contains(&b.id.0) {
                return true;
            }
            depth = b.depth;
        }
    }
    false
}

fn in_order(blocks: &[Block], ids: &[u64]) -> Result<Vec<u64>, EngineError> {
    Ok(places(blocks, ids)?.iter().map(|p| block_at(blocks, p).id.0).collect())
}

// Several blocks at once (the iPhone's block selection). Each call is one
// write and so one recorded change; blocks are taken in note order,
// whatever order the ids come in, and each once. Only the blocks named:
// a list item's nested items or a quote's children aren't taken along,
// except by a move, which never leaves an item's nested items behind.
impl Engine {
    /// The blocks' text as the Mac's Copy gives it: one line each, a
    /// picture as its Markdown.
    pub fn blocks_text(&self, uid: String, ids: Vec<u64>) -> Result<String, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            let lines: Vec<String> = places(&doc.blocks, &ids)?
                .iter()
                .map(|p| {
                    let b = block_at(&doc.blocks, p);
                    match b.kind {
                        BlockKind::Image { .. } => own_markdown(b),
                        _ => b.text.text.clone(),
                    }
                })
                .collect();
            Ok(lines.join("\n"))
        })
    }

    /// The blocks as Markdown, their list depths kept relative to the
    /// shallowest of them.
    pub fn blocks_markdown(&self, uid: String, ids: Vec<u64>) -> Result<String, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            let mut picked: Vec<Block> = places(&doc.blocks, &ids)?
                .iter()
                .map(|p| {
                    let mut b = block_at(&doc.blocks, p).clone();
                    b.children.clear();
                    b
                })
                .collect();
            let min = picked.iter().map(|b| b.depth).min().unwrap_or(0);
            for b in &mut picked {
                b.depth -= min;
            }
            clamp_from(&mut picked, 0);
            let doc = Document { blocks: picked, ..Default::default() };
            Ok(to_markdown(&doc).trim_end_matches('\n').to_string())
        })
    }
}

impl Engine {
    /// What each block is now, to pass back to `delete_blocks` (`seen`), in
    /// note order. The format is the engine's; it changes when anything
    /// about the block does (its text, marks, kind, depth, a picture's
    /// file or alt text, its children), not with its id or folding.
    pub fn block_fingerprints(&self, uid: String, ids: Vec<u64>) -> Result<Vec<SeenBlock>, EngineError> {
        self.with(|s| {
            let doc = s.lib.get(s.id(&uid)?).ok_or(EngineError::NotFound)?;
            Ok(places(&doc.blocks, &ids)?
                .iter()
                .map(|p| {
                    let b = block_at(&doc.blocks, p);
                    SeenBlock { id: b.id.0, fingerprint: fingerprint(b) }
                })
                .collect())
        })
    }

    /// Delete the blocks (a quote's children with it; a list item's nested
    /// items move up, as with `delete_block`). The note keeps one empty
    /// paragraph. An unknown id: nothing is deleted.
    ///
    /// `seen`: the blocks as they were when the delete was chosen
    /// (`block_fingerprints`; the iPhone deletes a few seconds later, after
    /// its Undo). Required: a block changed since, by a sync or anyone, or
    /// not among them, is kept, so an edit is never lost to a delete. The
    /// ids kept, in note order. For a delete at once, `delete_block`.
    pub fn delete_blocks(&self, uid: String, ids: Vec<u64>, seen: Vec<SeenBlock>) -> Result<Vec<u64>, EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let order = in_order(blocks, &ids)?;
            // Decided before anything goes: a delete moves nested items up,
            // which changes their fingerprints.
            let kept: Vec<u64> = order
                .iter()
                .copied()
                .filter(|&id| {
                    let now = find(blocks, id).map(|p| fingerprint(block_at(blocks, &p)));
                    seen.iter().find(|s| s.id == id).map(|s| &s.fingerprint) != now.as_ref()
                })
                .collect();
            // Last first, so the places of the others stay put.
            for id in order.into_iter().rev().filter(|id| !kept.contains(id)) {
                // Already gone with a quote it was in.
                if find(blocks, id).is_some() {
                    delete_one(blocks, id)?;
                }
            }
            Ok(kept)
        })
    }

    /// Copies of the blocks, in note order, with new ids, right after the
    /// last of them (and its nested items). Their ids.
    pub fn duplicate_blocks(&self, uid: String, ids: Vec<u64>) -> Result<Vec<u64>, EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let ps = places(blocks, &ids)?;
            let Some(last) = ps.last().cloned() else { return Ok(Vec::new()) };
            let copies = fresh(ps.iter().map(|p| block_at(blocks, p).clone()).collect());
            let made: Vec<u64> = copies.iter().map(|b| b.id.0).collect();
            let (list, i) = list_of(blocks, &last);
            let at = i + 1 + subtree(list, i);
            let n = copies.len();
            list.splice(at..at, copies);
            clamp_from(list, at);
            clamp_from(list, at + n);
            Ok(made)
        })
    }
}

impl Engine {
    /// Move the blocks, in note order, to just before block `before` (the
    /// end when `None`), each with its nested items. Before one of
    /// themselves: nothing moves.
    pub fn move_blocks(&self, uid: String, ids: Vec<u64>, before: Option<u64>) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let order = in_order(blocks, &ids)?;
            if let Some(b) = before {
                find(blocks, b).ok_or(EngineError::NotFound)?;
                if order.contains(&b) {
                    return Ok(());
                }
            }
            // A block nested under another one being moved goes with it,
            // not again on its own.
            for id in order {
                if !under_one_of(blocks, id, &ids) {
                    move_one(blocks, id, before)?;
                }
            }
            Ok(())
        })
    }

    /// Indent (`deeper`) or outdent the blocks, in note order, each once
    /// with its nested items, by the one-block rule. A ticked block under
    /// one that moved has gone with it. How many of `ids` moved; 0 saves
    /// nothing. A block not in the note: nothing changes.
    pub fn indent_blocks(&self, uid: String, ids: Vec<u64>, deeper: bool) -> Result<u32, EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            // "Under" as the note was before any of them moved: a sibling
            // outdented first doesn't become the next one's parent.
            let was = blocks.clone();
            let mut moved: Vec<u64> = Vec::new();
            for id in in_order(blocks, &ids)? {
                if under_one_of(&was, id, &moved) || indent_one(blocks, id, deeper)? {
                    moved.push(id);
                }
            }
            Ok(moved.len() as u32)
        })
    }

    /// Turn the blocks into `kind`, their text kept. One the phone can't
    /// edit (a picture) among them: none change.
    pub fn set_blocks_kind(&self, uid: String, ids: Vec<u64>, kind: BlockKindChoice) -> Result<(), EngineError> {
        // A refusal part way saves nothing: `edit_blocks` keeps the change
        // only when this returns Ok.
        self.edit_blocks(&uid, |_, blocks| {
            for id in in_order(blocks, &ids)? {
                set_kind_one(blocks, id, kind)?;
            }
            Ok(())
        })
    }

    /// `mark` on all of the blocks' text, or off if all of it has it
    /// already, as the Mac's ⌘B on a selection. Code blocks, pictures and
    /// empty blocks are left out.
    pub fn toggle_mark_blocks(&self, uid: String, ids: Vec<u64>, mark: crate::Mark) -> Result<(), EngineError> {
        self.edit_blocks(&uid, |_, blocks| {
            let ps = places(blocks, &ids)?;
            let marked = |b: &Block| !fixed(&b.kind) && !matches!(b.kind, BlockKind::Code { .. }) && !b.text.is_empty();
            let (get, set) = (mark.get(), mark.set());
            let targets: Vec<Vec<usize>> = ps.into_iter().filter(|p| marked(block_at(blocks, p))).collect();
            let all = targets.iter().all(|p| {
                let t = &block_at(blocks, p).text;
                t.all_marks(0..t.text.len(), get)
            });
            for p in &targets {
                let (list, i) = list_of(blocks, p);
                let t = &mut list[i].text;
                let n = t.text.len();
                t.update_marks(0..n, |m| set(m, !all));
            }
            Ok(())
        })
    }
}

/// A table as the phone shows it (swift-api-gaps.md §3).
#[derive(Debug, Clone, PartialEq)]
pub struct TableView {
    /// Rows, then cells, then the cell's runs.
    pub rows: Vec<Vec<Vec<crate::Run>>>,
    /// The first row is a header row.
    pub header: bool,
    /// Column widths in points; `None`: from the content.
    pub widths: Option<Vec<f32>>,
}

pub const NOT_A_TABLE: &str = "not a table";

fn block_mut<'a>(blocks: &'a mut [Block], path: &[usize]) -> &'a mut Block {
    let mut b = &mut blocks[path[0]];
    for &i in &path[1..] {
        b = &mut b.children[i];
    }
    b
}

impl Engine {
    /// Change table `block_id` of note `uid` with `f`; refused if that
    /// block isn't a table. Saved only if it changed. Cell texts are never
    /// written here.
    pub(crate) fn edit_table(&self, uid: &str, block_id: u64, f: impl FnOnce(&mut learning_skills_core::block::Table)) -> Result<(), EngineError> {
        self.edit_blocks(uid, |_, blocks| {
            let path = find(blocks, block_id).ok_or(EngineError::NotFound)?;
            match &mut block_mut(blocks, &path).kind {
                BlockKind::Table(t) => {
                    f(t);
                    Ok(())
                }
                _ => Err(EngineError::NotEditable { reason: NOT_A_TABLE.into() }),
            }
        })
    }

    /// Table `block_id` of note `uid`: its cells' runs, its header row,
    /// its widths.
    pub fn table(&self, uid: String, block_id: u64) -> Result<TableView, EngineError> {
        self.read_block(&uid, block_id, |b| match &b.kind {
            BlockKind::Table(t) => Ok(TableView {
                rows: t.rows.iter().map(|r| r.iter().map(|c| crate::runs_of(&c.text)).collect()).collect(),
                header: t.header,
                widths: t.widths.clone(),
            }),
            _ => Err(EngineError::NotEditable { reason: NOT_A_TABLE.into() }),
        })?
    }

    /// Header Row on or off (a value, not a toggle: a tap made on a stale
    /// view changes nothing).
    pub fn set_table_header(&self, uid: String, block_id: u64, on: bool) -> Result<(), EngineError> {
        self.edit_table(&uid, block_id, |t| t.header = on)
    }

    /// Distribute Columns Evenly: equal widths, keeping the stored total
    /// (or the default width for each column), as core's `table_distribute`.
    pub fn distribute_table_columns(&self, uid: String, block_id: u64) -> Result<(), EngineError> {
        use learning_skills_core::editor::cells::{DEFAULT_WIDTH, MIN_WIDTH};
        self.edit_table(&uid, block_id, |t| {
            let n = t.cols().max(1);
            let total: f32 = match &t.widths {
                Some(w) if w.len() == n => w.iter().sum(),
                _ => DEFAULT_WIDTH * n as f32,
            };
            t.widths = Some(vec![(total / n as f32).max(MIN_WIDTH); n]);
        })
    }
}
