//! Note links in the editor: the `[[` popup that searches notes (and a
//! note's headings and blocks) and inserts a link, the notes known to
//! exist (a link to any other is drawn dimmed), backlinks, and opening a
//! link at its heading or block.
//!
//! The Workspace owns the library; it gives the editor a `LinkIndex` of
//! the notes (titles, slugs, parents, dates) whenever they change, and a
//! note's blocks (`Outline`) when the popup asks for them
//! (`EditorEvent::NeedOutline`).

use super::{Editor, EditorEvent, Key};
use crate::design::{Pointer, color};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::links::{self, NoteLink};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, Pos, Sel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Rows of results the popup shows (the Create row comes after them).
pub const ROWS: usize = 8;
/// A block's text in the popup, and a block link's shown text: at most this.
pub const PREVIEW: usize = 60;

pub struct NoteEntry {
    pub id: DocId,
    pub slug: String,
    pub title: String,
    title_l: String,
    /// The parent's title ("" at the top).
    pub path: String,
    pub modified_at: i64,
}

/// The notes, for the popup's search and to tell a broken link.
#[derive(Default)]
pub struct LinkIndex {
    pub notes: Vec<NoteEntry>,
    by_slug: HashMap<String, usize>,
    by_id: HashMap<DocId, usize>,
    /// The note in the editor.
    pub current: Option<DocId>,
    /// Not built yet: every link counts as existing.
    empty: bool,
}

thread_local! {
    static INDEX: RefCell<Rc<LinkIndex>> = RefCell::new(Rc::new(LinkIndex { empty: true, ..Default::default() }));
    /// What "Copy link to block" copied: the block's first words, for the
    /// shown text when that link is pasted.
    static COPIED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

pub fn set_index(ix: LinkIndex) {
    INDEX.with(|i| *i.borrow_mut() = Rc::new(ix));
}

pub fn index() -> Rc<LinkIndex> {
    INDEX.with(|i| i.borrow().clone())
}

/// Whether a link mark's URL points at a note that exists (any link that
/// isn't a note link does, as far as this goes).
pub fn exists(url: &str) -> bool {
    let Some(link) = NoteLink::from_url(url) else { return true };
    INDEX.with(|i| {
        let i = i.borrow();
        i.empty || link.note.is_empty() || i.by_slug.contains_key(&link.note)
    })
}

pub use learning_skills_core::links::shown_title;

impl LinkIndex {
    pub fn build(lib: &Library, current: Option<DocId>) -> Self {
        let mut ix = LinkIndex { current, ..Default::default() };
        let mut stack: Vec<DocId> = lib.roots().iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            stack.extend(lib.children(id).iter().rev().copied());
            let Some(doc) = lib.get(id) else { continue };
            let title = shown_title(&doc.title.text);
            let path = lib.parent(id).and_then(|p| lib.get(p)).map(|p| shown_title(&p.title.text)).unwrap_or_default();
            let slug = lib.slug(id).unwrap_or("").to_string();
            let i = ix.notes.len();
            if !slug.is_empty() {
                ix.by_slug.insert(slug.clone(), i);
            }
            ix.by_id.insert(id, i);
            ix.notes.push(NoteEntry { id, title_l: title.to_lowercase(), slug, title, path, modified_at: doc.modified_at });
        }
        ix
    }

    pub fn by_slug(&self, slug: &str) -> Option<&NoteEntry> {
        self.by_slug.get(slug).map(|&i| &self.notes[i])
    }

    pub fn by_id(&self, id: DocId) -> Option<&NoteEntry> {
        self.by_id.get(&id).map(|&i| &self.notes[i])
    }

    /// The note a link's target means: its slug, else a title as written
    /// (case ignored) for `[[Title]]` text not yet converted.
    pub fn resolve(&self, target: &str) -> Option<&NoteEntry> {
        if let Some(n) = self.by_slug(target) {
            return Some(n);
        }
        let t = target.trim().to_lowercase();
        self.notes.iter().find(|n| n.title_l == t)
    }

    /// Notes whose title has `query` in it (case ignored), best first:
    /// the title is the query, starts with it, has a word starting with
    /// it, has it; then the most recently changed. An empty query: the
    /// most recently changed. At most `limit`, indexes into `notes`.
    pub fn search(&self, query: &str, limit: usize) -> Vec<usize> {
        let q = query.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let mut hits: Vec<(u8, std::cmp::Reverse<i64>, usize)> = self
            .notes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let tier = if q.is_empty() { 0 } else { crate::search_overlay::title_tier(&n.title_l, &q) };
                (tier < 4).then_some((tier, std::cmp::Reverse(n.modified_at), i))
            })
            .collect();
        hits.sort_unstable();
        hits.truncate(limit);
        hits.into_iter().map(|(_, _, i)| i).collect()
    }
}

/// A note's headings and blocks, for `[[Title#` and `[[Title#^`.
pub struct Outline {
    pub headings: Vec<(BlockId, String)>,
    /// Text blocks: id, anchor, first `PREVIEW` characters.
    pub blocks: Vec<(BlockId, Option<String>, String)>,
}

impl Outline {
    pub fn of(blocks: &[Block]) -> Self {
        let mut o = Outline { headings: Vec::new(), blocks: Vec::new() };
        for b in blocks {
            if matches!(b.kind, BlockKind::Heading { .. }) {
                o.headings.push((b.id, b.text.text.trim().to_string()));
            }
            if !b.kind.is_atomic() && !b.text.text.trim().is_empty() {
                o.blocks.push((b.id, b.anchor.clone(), links::first_words(&b.text.text, PREVIEW)));
            }
        }
        o
    }
}

/// What's typed after `[[`: `title`, `title#heading`, `title#^block`,
/// any of them `|alias`.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub title: String,
    pub part: Part,
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Note,
    Heading(String),
    Block(String),
}

pub fn parse_query(s: &str) -> Query {
    let (target, alias) = match s.split_once('|') {
        Some((t, a)) => (t, Some(a.to_string())),
        None => (s, None),
    };
    let (title, part) = if let Some((t, b)) = target.split_once("#^") {
        (t, Part::Block(b.to_string()))
    } else if let Some((t, h)) = target.split_once('#') {
        (t, Part::Heading(h.to_string()))
    } else {
        (target, Part::Note)
    };
    Query { title: title.trim().to_string(), part, alias }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A note, by index into the `LinkIndex`.
    Note(usize),
    Heading { note: usize, text: String },
    Block { note: usize, id: BlockId, anchor: Option<String>, preview: String },
    /// "Create note …": a new note under this one, with this title.
    Create(String),
}

/// The `[[` popup, while it's open.
pub struct WikiPopup {
    pub block: BlockId,
    /// Where `[[` starts in the block's text.
    pub start: usize,
    pub cursor: usize,
    pub query: Query,
    pub rows: Vec<Row>,
    /// Where it's drawn: under the `[[`, from the last frame's layout.
    pub at: Option<Point<Pixels>>,
}

fn contains_ci(hay: &str, q: &str) -> bool {
    q.is_empty() || hay.to_lowercase().contains(&q.to_lowercase())
}

/// The popup's rows for `q`. `outline` gives a note's headings and
/// blocks (`None`: not loaded yet).
pub fn rows_for(ix: &LinkIndex, q: &Query, outline: &dyn Fn(usize) -> Option<Rc<Outline>>) -> Vec<Row> {
    match &q.part {
        Part::Note => {
            let mut rows: Vec<Row> = ix.search(&q.title, ROWS).into_iter().map(Row::Note).collect();
            let exact = ix.notes.iter().any(|n| n.title_l == q.title.to_lowercase());
            if !q.title.is_empty() && !exact && q.alias.is_none() {
                rows.push(Row::Create(q.title.clone()));
            }
            rows
        }
        Part::Heading(h) | Part::Block(h) => {
            // The note: the title typed, else the best match for it; an
            // empty title is this note.
            let note = if q.title.is_empty() {
                ix.current.and_then(|c| ix.by_id.get(&c).copied())
            } else {
                ix.notes.iter().position(|n| n.title_l == q.title.to_lowercase()).or_else(|| ix.search(&q.title, 1).first().copied())
            };
            let Some(note) = note else { return Vec::new() };
            let Some(o) = outline(note) else { return Vec::new() };
            if matches!(q.part, Part::Heading(_)) {
                o.headings
                    .iter()
                    .filter(|(_, t)| contains_ci(t, h))
                    .take(ROWS)
                    .map(|(_, t)| Row::Heading { note, text: t.clone() })
                    .collect()
            } else {
                o.blocks
                    .iter()
                    .filter(|(_, _, p)| contains_ci(p, h))
                    .take(ROWS)
                    .map(|(id, a, p)| Row::Block { note, id: *id, anchor: a.clone(), preview: p.clone() })
                    .collect()
            }
        }
    }
}

/// A link to put in, for a row: its shown text and URL, and a block to
/// give an anchor (its note, id and the anchor) when it had none.
pub struct Pick {
    pub shown: String,
    pub url: String,
    pub anchor: Option<(DocId, BlockId, String)>,
}

pub fn pick(ix: &LinkIndex, q: &Query, row: &Row, taken: &dyn Fn(usize, &str) -> bool) -> Option<Pick> {
    let alias = q.alias.as_deref().map(str::trim).filter(|a| !a.is_empty()).map(str::to_string);
    match row {
        Row::Note(i) => {
            let n = ix.notes.get(*i)?;
            Some(Pick { shown: alias.unwrap_or_else(|| n.title.clone()), url: NoteLink::note(&n.slug).url(), anchor: None })
        }
        Row::Heading { note, text } => {
            let n = ix.notes.get(*note)?;
            let link = NoteLink { note: n.slug.clone(), heading: Some(text.clone()), anchor: None };
            Some(Pick { shown: alias.unwrap_or_else(|| format!("{} › {text}", n.title)), url: link.url(), anchor: None })
        }
        Row::Block { note, id, anchor, preview } => {
            let n = ix.notes.get(*note)?;
            let (a, made) = match anchor {
                Some(a) => (a.clone(), None),
                None => {
                    let a = links::new_anchor(&|s| taken(*note, s));
                    (a.clone(), Some((n.id, *id, a)))
                }
            };
            let link = NoteLink { note: n.slug.clone(), heading: None, anchor: Some(a) };
            Some(Pick { shown: alias.unwrap_or_else(|| preview.clone()), url: link.url(), anchor: made })
        }
        Row::Create(_) => None,
    }
}

/// The block a link opens at, by index: the one with its anchor, or the
/// heading with its text (case ignored). `None` for a link to the note,
/// or when that block or heading isn't there.
pub fn target_block(blocks: &[Block], link: &NoteLink) -> Option<usize> {
    if let Some(a) = &link.anchor {
        return blocks.iter().position(|b| b.anchor.as_deref() == Some(a.as_str()));
    }
    let h = link.heading.as_ref()?.trim().to_lowercase();
    blocks.iter().position(|b| matches!(b.kind, BlockKind::Heading { .. }) && b.text.text.trim().to_lowercase() == h)
}

/// Backlinks live in core (the engine shows them too).
pub use learning_skills_core::links::{Backlink, backlinks};

/// After a rename of note `slug` from `old` to `new`: links to it that
/// show the old title show the new one (an alias stays). Whether any did.
pub fn retitle_links(blocks: &mut [Block], slug: &str, old: &str, new: &str) -> bool {
    let mut changed = false;
    for b in blocks.iter_mut() {
        let spans: Vec<(std::ops::Range<usize>, bool)> = b
            .text
            .spans()
            .map(|(r, m)| {
                let to_it = m.link.as_deref().and_then(NoteLink::from_url).is_some_and(|l| l.note == slug && l.heading.is_none() && l.anchor.is_none());
                (r.clone(), to_it && b.text.text[r] == *old)
            })
            .collect();
        // Back to front, so earlier ranges stay put.
        for (r, hit) in spans.into_iter().rev() {
            if hit {
                let marks = b.text.marks_at_run(r.start);
                let mut ins = learning_skills_core::RichText::default();
                ins.push(new, marks);
                b.text.replace(r, &ins);
                changed = true;
            }
        }
        changed |= retitle_links(&mut b.children, slug, old, new);
    }
    changed
}

/// `[[…]]` pasted on its own: the link, and the text it shows.
pub fn pasted_link(text: &str, own: Option<&Outline>) -> Option<(String, String)> {
    let t = text.trim();
    let inner = t.strip_prefix("[[")?.strip_suffix("]]")?;
    let (mut link, alias) = links::parse_wiki(inner)?;
    let ix = index();
    let note = if link.note.is_empty() { ix.current.and_then(|c| ix.by_id(c)) } else { ix.resolve(&link.note) };
    let note = note?;
    if !link.note.is_empty() {
        link.note = note.slug.clone();
    }
    let shown = alias.or_else(|| {
        let a = link.anchor.as_ref()?;
        let copied = COPIED.with(|c| c.borrow().get(&link.url()).cloned());
        copied.or_else(|| own.filter(|_| ix.current == Some(note.id))?.blocks.iter().find(|(_, x, _)| x.as_deref() == Some(a)).map(|(_, _, p)| p.clone()))
    });
    let shown = shown.unwrap_or_else(|| match &link.heading {
        Some(h) => format!("{} › {h}", note.title),
        None => note.title.clone(),
    });
    Some((link.url(), shown))
}

impl Editor {
    /// The popup after an edit or a move: its query follows the text
    /// between `[[` and the caret; it closes when the caret leaves, the
    /// `[[` is gone, or `]]` or a line break is typed.
    pub(super) fn wiki_refresh(&mut self) {
        let Some(w) = self.wiki.as_ref() else { return };
        let (block, start) = (w.block, w.start);
        let Some(sel) = self.core.sel.filter(|s| s.is_collapsed() && s.caret.block == block) else {
            self.wiki = None;
            return;
        };
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == block) else {
            self.wiki = None;
            return;
        };
        let t = &b.text.text;
        let end = sel.caret.offset;
        if end < start + 2 || t.get(start..start + 2) != Some("[[") || !t.is_char_boundary(end) {
            self.wiki = None;
            return;
        }
        let typed = &t[start + 2..end];
        if typed.contains("]]") || typed.contains('\n') || typed.contains("[[") || typed.chars().count() > 200 {
            self.wiki = None;
            return;
        }
        let query = parse_query(typed);
        let ix = index();
        let own = (self.core.doc.blocks.as_slice(), ix.current);
        let need = std::cell::Cell::new(None);
        let rows = {
            let outlines = &self.outlines;
            let outline = |note: usize| -> Option<Rc<Outline>> {
                let id = ix.notes.get(note)?.id;
                if own.1 == Some(id) {
                    return Some(Rc::new(Outline::of(own.0)));
                }
                let o = outlines.get(&id).cloned();
                if o.is_none() {
                    need.set(Some(id));
                }
                o
            };
            rows_for(&ix, &query, &outline)
        };
        if let Some(id) = need.get() {
            self.outline_wanted = Some(id);
        }
        let w = self.wiki.as_mut().unwrap();
        if w.query != query {
            w.cursor = 0;
        }
        w.query = query;
        w.cursor = w.cursor.min(rows.len().saturating_sub(1));
        w.rows = rows;
    }

    /// Text just went in: `[[` (not `![[`, not in code) opens the popup.
    pub(super) fn wiki_after_text(&mut self, text: &str) {
        if self.wiki.is_some() {
            self.wiki_refresh();
            return;
        }
        if !text.ends_with('[') || self.read_only {
            return;
        }
        let Some(sel) = self.core.sel.filter(|s| s.is_collapsed()) else { return };
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == sel.caret.block) else { return };
        if matches!(b.kind, BlockKind::Code { .. }) || b.kind.is_atomic() {
            return;
        }
        let at = sel.caret.offset;
        let t = &b.text.text;
        if at < 2 || t.get(at - 2..at) != Some("[[") || t[..at - 2].ends_with('!') || t[..at - 2].ends_with('[') {
            return;
        }
        if b.text.marks_at_run(at - 2).code {
            return;
        }
        self.wiki = Some(WikiPopup { block: b.id, start: at - 2, cursor: 0, query: parse_query(""), rows: Vec::new(), at: None });
        self.wiki_refresh();
    }

    /// Keys while the popup is open: ↑/↓ choose, Enter or Tab put the link
    /// in, Escape closes it (what's typed stays). Others go on (and the
    /// popup follows the text).
    pub(super) fn key_wiki(&mut self, key: Key, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.wiki.as_mut() else { return false };
        match key {
            Key::Escape => {
                self.wiki = None;
                true
            }
            Key::Up | Key::SelectUp => {
                w.cursor = w.cursor.saturating_sub(1);
                true
            }
            Key::Down | Key::SelectDown => {
                if !w.rows.is_empty() {
                    w.cursor = (w.cursor + 1).min(w.rows.len() - 1);
                }
                true
            }
            Key::Enter | Key::ShiftEnter | Key::Tab => {
                if w.rows.is_empty() {
                    // Nothing to put in: Enter is Enter again.
                    self.wiki = None;
                    return false;
                }
                let i = w.cursor;
                self.wiki_choose(i, cx);
                true
            }
            _ => false,
        }
    }

    /// Row `i` chosen: `[[query` becomes the link, as one undo step.
    pub(super) fn wiki_choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(w) = self.wiki.take() else { return };
        let Some(row) = w.rows.get(i).cloned() else { return };
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == w.block) else { return };
        let caret = self.core.sel.map_or(w.start + 2, |s| s.caret.offset);
        // A `]]` right after the caret goes too.
        let end = if b.text.text[caret..].starts_with("]]") { caret + 2 } else { caret };
        let range = w.start..end;
        let ix = index();
        if let Row::Create(title) = &row {
            cx.emit(EditorEvent::CreateLinked { title: title.clone(), block: w.block, range });
            return;
        }
        let own = ix.current;
        let outlines = &self.outlines;
        let blocks = &self.core.doc.blocks;
        let taken = |note: usize, s: &str| {
            let Some(n) = ix.notes.get(note) else { return false };
            if Some(n.id) == own {
                blocks.iter().any(|b| b.anchor.as_deref() == Some(s))
            } else {
                outlines.get(&n.id).is_some_and(|o| o.blocks.iter().any(|(_, a, _)| a.as_deref() == Some(s)))
            }
        };
        let Some(mut p) = pick(&ix, &w.query, &row, &taken) else { return };
        if let Some((doc, block, a)) = p.anchor.take() {
            if Some(doc) == own {
                // This note: the anchor in the editor, kept through undo.
                if let Some(made) = self.core.anchor_block(block) {
                    let link = NoteLink { note: ix.by_id(doc).map(|n| n.slug.clone()).unwrap_or_default(), heading: None, anchor: Some(made) };
                    p.url = link.url();
                }
            } else {
                self.outlines.remove(&doc);
                cx.emit(EditorEvent::AnchorBlock { doc, block, anchor: a });
            }
        }
        self.core.insert_link(w.block, range, &p.shown, &p.url);
        self.vim.insert_moved(&mut self.core);
        self.reveal = Some(0);
        cx.notify();
    }

    /// A note's blocks, for the popup's `#` and `#^`.
    pub fn set_outline(&mut self, id: DocId, blocks: &[Block], cx: &mut Context<Self>) {
        self.outlines.insert(id, Rc::new(Outline::of(blocks)));
        self.wiki_refresh();
        cx.notify();
    }

    /// The caret's block, as `[[slug#^anchor]]` on the clipboard (the
    /// block gets an anchor if it has none).
    pub(crate) fn copy_block_link(&mut self, cx: &mut Context<Self>) {
        let ix = index();
        let Some(note) = ix.current.and_then(|c| ix.by_id(c)) else { return };
        let Some(sel) = self.core.sel else { return };
        let block = sel.caret.block;
        let Some(anchor) = self.core.anchor_block(block) else { return };
        let link = NoteLink { note: note.slug.clone(), heading: None, anchor: Some(anchor) };
        if let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == block) {
            let words = links::first_words(&b.text.text, PREVIEW);
            if !words.is_empty() {
                COPIED.with(|c| c.borrow_mut().insert(link.url(), words));
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(format!("[[{}]]", link.target())));
        self.show_notice_for("Link to block copied".into(), std::time::Duration::from_secs(2), cx);
    }

    /// Pasted text that is one `[[…]]`: a link, as when picked in the popup,
    /// where a plain paste would land (with no caret too).
    pub(super) fn paste_link(&mut self, text: &str) -> bool {
        let own = Outline::of(&self.core.doc.blocks);
        let Some((url, shown)) = pasted_link(text, Some(&own)) else { return false };
        self.core.paste_link(&shown, &url);
        true
    }

    /// Open at a link's heading or block: scroll to it and light it up for
    /// a moment. `false` (and the note's top) if it isn't there.
    pub fn reveal_link(&mut self, link: &NoteLink, cx: &mut Context<Self>) -> bool {
        if link.anchor.is_none() && link.heading.is_none() {
            return true;
        }
        let Some(i) = target_block(&self.core.doc.blocks, link) else {
            self.list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
            self.show_notice_for(
                if link.anchor.is_some() { "That block isn't in this note any more" } else { "That heading isn't in this note any more" }.into(),
                std::time::Duration::from_secs(3),
                cx,
            );
            return false;
        };
        self.reveal_block(i, cx);
        true
    }

    /// Scroll block `i` into view (near the top) and light it up, the
    /// caret at its start. No light with Reduce Motion (or fades off).
    pub fn reveal_block(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(b) = self.core.doc.blocks.get(i) else { return };
        let id = b.id;
        self.core.sel = Some(Sel::caret(Pos { block: id, offset: 0 }));
        if crate::design::motion::reduced() {
            self.reveal = None;
            self.list.scroll_to(gpui::ListOffset { item_ix: i + 1, offset_in_item: px(-48.) });
            cx.notify();
        } else {
            self.light_blocks(vec![id], FLASH, cx);
        }
    }

    /// Scroll to the first of `ids` (top-level blocks) and light them all
    /// up for `lasting`, fading. The caret stays where it is (the AI
    /// showing you a passage). The ones not in the note are left out;
    /// false when none is.
    pub fn light_blocks(&mut self, mut ids: Vec<BlockId>, lasting: std::time::Duration, cx: &mut Context<Self>) -> bool {
        ids.retain(|id| self.core.doc.blocks.iter().any(|b| b.id == *id));
        let Some(i) = ids.first().and_then(|id| self.core.doc.blocks.iter().position(|b| b.id == *id)) else { return false };
        self.reveal = None;
        self.list.scroll_to(gpui::ListOffset { item_ix: i + 1, offset_in_item: px(-48.) });
        self.tint_blocks(ids, lasting, cx)
    }

    /// Light up `ids` (top-level blocks) for `lasting`, fading, where
    /// they are: no scrolling, the caret kept (the tint after an AI
    /// edit). False when none is in the note.
    pub fn tint_blocks(&mut self, mut ids: Vec<BlockId>, lasting: std::time::Duration, cx: &mut Context<Self>) -> bool {
        ids.retain(|id| self.core.doc.blocks.iter().any(|b| b.id == *id));
        if ids.is_empty() {
            return false;
        }
        let now = cx.background_executor().now();
        self.flash = Some((ids, now, lasting, now));
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                let done = this
                    .update(cx, |ed, cx| {
                        cx.notify();
                        let now = cx.background_executor().now();
                        match ed.flash.as_mut() {
                            Some((_, t, d, seen)) => {
                                *seen = now;
                                now.saturating_duration_since(*t) >= *d
                            }
                            None => true,
                        }
                    })
                    .unwrap_or(true);
                if done {
                    let _ = this.update(cx, |ed, cx| {
                        ed.flash = None;
                        cx.notify();
                    });
                    break;
                }
            }
        }));
        cx.notify();
        true
    }

    /// How lit block `id` is now (0 when not, 1 just lit).
    pub(crate) fn flash_of(&self, id: BlockId) -> f32 {
        match &self.flash {
            Some((ids, t, d, seen)) if ids.contains(&id) => 1. - (seen.saturating_duration_since(*t).as_secs_f32() / d.as_secs_f32()).min(1.),
            _ => 0.,
        }
    }

    /// The popup, drawn under the `[[`.
    pub(super) fn wiki_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.wiki.as_ref()?;
        let at = w.at?;
        let ix = index();
        // Drawn as every menu is; the keys stay in the note.
        let mut list = crate::design::menu::ground(div().id("wiki-popup"))
            .flex()
            .flex_col()
            .w(px(360.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if w.rows.is_empty() {
            let msg = match &w.query.part {
                Part::Note => "No notes",
                Part::Heading(_) => "No headings",
                Part::Block(_) => "No blocks",
            };
            list = list.child(crate::design::menu::row_look(div(), false).text_color(color::muted_foreground()).child(msg));
        }
        for (i, row) in w.rows.iter().enumerate() {
            let selected = i == w.cursor;
            let (main, sub): (String, String) = match row {
                Row::Note(n) => ix.notes.get(*n).map(|n| (n.title.clone(), n.path.clone())).unwrap_or_default(),
                Row::Heading { text, .. } => (format!("# {text}"), String::new()),
                Row::Block { preview, .. } => (preview.clone(), String::new()),
                Row::Create(t) => (format!("Create Note \u{201c}{t}\u{201d}"), "under this note".into()),
            };
            let create = matches!(row, Row::Create(_));
            list = list.child(
                crate::design::menu::row_look(div().id(("wiki-row", i)), selected)
                    .cursor_control()
                    .hover(|d| d.bg(color::accent()))
                    .when(create, |d| d.border_t_1().border_color(color::border()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ed, _, _, cx| {
                            cx.stop_propagation();
                            ed.wiki_choose(i, cx);
                        }),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(main))
                    .when(!sub.is_empty(), |d| {
                        d.child(div().flex_shrink_0().max_w(px(140.)).truncate().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).child(sub))
                    }),
            );
        }
        Some(
            deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(crate::design::motion::fade_in(list, "wiki-popup-fade")))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// The foot of the note: the notes that link here.
    pub(super) fn backlinks_section(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.backlinks.is_empty() {
            return div().w_full().h(px(24.)).into_any_element();
        }
        let mut d = div()
            .debug_selector(|| "editor-end-row".into())
            .px(px(32.))
            .pt(px(40.))
            .pb(px(32.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .pb(px(6.))
                    .mb(px(4.))
                    .border_b_1()
                    .border_color(color::border())
                    .text_size(px(crate::design::shape::ui_small()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color::muted_foreground())
                    .child(linked_from(self.backlinks.len())),
            );
        for (i, b) in self.backlinks.iter().enumerate() {
            let (doc, block) = (b.doc, b.block);
            d = d.child(
                div()
                    .id(("backlink", i))
                    .debug_selector(move || format!("backlink-{i}"))
                    .flex()
                    .flex_col()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(crate::design::shape::radius()))
                    .cursor_control()
                    .hover(|d| d.bg(color::accent()))
                    // A right press or a Control-click: its menu.
                    .on_mouse_down(MouseButton::Right, cx.listener(move |_, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(EditorEvent::BacklinkMenu { doc, block, at: ev.position });
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |_, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if crate::context_menu::asks(ev) {
                            cx.emit(EditorEvent::BacklinkMenu { doc, block, at: ev.position });
                        }
                    }))
                    .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| {
                        // A Control-click opened its menu instead.
                        if !ev.modifiers().control {
                            cx.emit(EditorEvent::OpenBacklink { doc, block, background: ev.modifiers().platform })
                        }
                    }))
                    .child(div().text_size(px(crate::design::shape::ui_text())).text_color(color::link()).child(b.title.clone()))
                    .child(div().text_size(px(crate::design::shape::ui_small())).text_color(color::muted_foreground()).line_clamp(2).child(b.line.clone())),
            );
        }
        super::reading_row(d, self.full_width).into_any_element()
    }
}

/// The heading over a note's backlinks: the plainer word, as the
/// iPhone's design says it.
pub(super) fn linked_from(n: usize) -> String {
    format!("Linked from ({n})")
}

/// How long an opened block stays lit.
pub const FLASH: std::time::Duration = std::time::Duration::from_millis(1000);
/// The tint on the blocks an AI edit changed (ai-control.md §2).
pub const AI_TINT: std::time::Duration = std::time::Duration::from_millis(1500);
/// How long the AI's "look here" stays lit, fading.
pub const HIGHLIGHT: std::time::Duration = std::time::Duration::from_millis(3000);

#[cfg(test)]
thread_local! {
    /// How many times `moved_to` scanned the library (the preview test).
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where a block link's block went when the note it names doesn't hold
/// it (or that note is gone): the one note in the library, other than
/// `named`, with a block whose anchor is exactly `anchor`. Several such
/// blocks in one note (the "↳ also edited on …" copy) count once; none,
/// or two notes or more, is `None`: no guess. An anchor that can't be one
/// (empty, or a character no anchor has) scans nothing. A note in Deleted
/// Notes isn't in the library, so it never matches.
///
/// His own UI only, following a link and its preview: it ignores AI
/// access on purpose, and nothing the AI's tools call uses it.
pub fn moved_to(lib: &Library, anchor: &str, named: Option<DocId>) -> Option<DocId> {
    if !links::is_anchor(anchor) {
        return None;
    }
    #[cfg(test)]
    SCANS.set(SCANS.get() + 1);
    let mut found = None;
    let mut stack: Vec<DocId> = lib.roots().to_vec();
    while let Some(id) = stack.pop() {
        stack.extend_from_slice(lib.children(id));
        if Some(id) == named {
            continue;
        }
        let Some(doc) = lib.get(id) else { continue };
        if doc.blocks.iter().any(|b| b.anchor.as_deref() == Some(anchor)) {
            if found.is_some() {
                return None;
            }
            found = Some(id);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::RichText;

    fn lib() -> Library {
        let mut l = Library::new();
        for (title, m) in [("Rust", 10), ("Rust ownership", 30), ("Learning Rust", 20), ("Trust", 40), ("Crusty notes", 50), ("Other", 60)] {
            let id = l.add_for_tests(title, None);
            l.get_mut(id).unwrap().modified_at = m;
        }
        l
    }

    fn titles(ix: &LinkIndex, q: &str) -> Vec<String> {
        ix.search(q, ROWS).into_iter().map(|i| ix.notes[i].title.clone()).collect()
    }

    #[::core::prelude::v1::test]
    fn the_backlinks_heading_says_linked_from() {
        assert_eq!(linked_from(2), "Linked from (2)");
        let code = include_str!("wikilink.rs").split("#[cfg(test)]").next().unwrap();
        assert!(!code.contains(concat!("\"Back", "links (")), "the old heading is gone");
        assert!(code.contains(".child(linked_from(self.backlinks.len()))"), "the foot uses it");
    }

    #[::core::prelude::v1::test]
    fn the_popup_ranks_titles_like_search() {
        let ix = LinkIndex::build(&lib(), None);
        // exact, prefix, word start, contains (newest first within each)
        assert_eq!(titles(&ix, "rust"), ["Rust", "Rust ownership", "Learning Rust", "Crusty notes", "Trust"]);
        assert_eq!(titles(&ix, "RUST O"), ["Rust ownership"]);
        // nothing typed: the most recently changed
        assert_eq!(titles(&ix, "")[..2], ["Other".to_string(), "Crusty notes".to_string()]);
    }

    #[::core::prelude::v1::test]
    fn a_block_link_opens_at_its_block() {
        let mut blocks: Vec<Block> = (1..=5)
            .map(|i| {
                let mut b = Block::new(BlockId(i), if i == 2 { BlockKind::Heading { level: 2 } } else { BlockKind::Text });
                b.text = RichText::plain(format!("block {i}"));
                b
            })
            .collect();
        blocks[3].anchor = Some("ab12cd".into());
        let at = |t: &str| target_block(&blocks, &NoteLink::parse_target(t));
        assert_eq!(at("n#^ab12cd"), Some(3));
        assert_eq!(at("n#Block 2"), Some(1), "a heading, case ignored");
        assert_eq!(at("n#^gone00"), None, "not there: the note's top");
        assert_eq!(at("n"), None, "a link to the note");
        // Through the Markdown it's stored as, and after the block moves.
        let md = learning_skills_core::format::markdown::to_markdown(&learning_skills_core::Document { blocks: blocks.clone(), ..Default::default() });
        let mut back = learning_skills_core::format::markdown::from_markdown(&md);
        back.swap(0, 3);
        assert_eq!(target_block(&back, &NoteLink::parse_target("n#^ab12cd")), Some(0));
        assert_eq!(back[0].text.text, "block 4");
    }

    #[::core::prelude::v1::test]
    fn queries_parse() {
        assert_eq!(parse_query("Art of"), Query { title: "Art of".into(), part: Part::Note, alias: None });
        assert_eq!(parse_query("Art#Intro").part, Part::Heading("Intro".into()));
        assert_eq!(parse_query("Art#^first").part, Part::Block("first".into()));
        assert_eq!(parse_query("Art|the art").alias.as_deref(), Some("the art"));
        assert_eq!(parse_query("#^x").title, "");
    }

    #[::core::prelude::v1::test]
    fn rows_offer_create_and_outline() {
        let mut l = lib();
        let id = l.add_for_tests("Notes", None);
        let mut h = Block::new(BlockId(1), BlockKind::Heading { level: 2 });
        h.text = RichText::plain("Intro");
        let mut p = Block::new(BlockId(2), BlockKind::Text);
        p.text = RichText::plain("A first paragraph");
        p.anchor = Some("ab12cd".into());
        l.get_mut(id).unwrap().blocks = vec![h, p];
        let ix = LinkIndex::build(&l, None);
        let none = |_: usize| None;
        let rows = rows_for(&ix, &parse_query("rust"), &none);
        assert_eq!(rows.len(), 5, "no Create: a note is called that");
        let rows = rows_for(&ix, &parse_query("rus"), &none);
        assert_eq!(rows.last(), Some(&Row::Create("rus".into())));
        let doc = l.get(id).unwrap().blocks.clone();
        let outline = move |_: usize| Some(Rc::new(Outline::of(&doc)));
        let rows = rows_for(&ix, &parse_query("Notes#in"), &outline);
        assert!(matches!(&rows[..], [Row::Heading { text, .. }] if text == "Intro"));
        let rows = rows_for(&ix, &parse_query("Notes#^para"), &outline);
        assert!(matches!(&rows[..], [Row::Block { anchor: Some(a), .. }] if a == "ab12cd"));
        // A pick: the shown text and URL.
        let p = pick(&ix, &parse_query("Notes#^para|that"), &rows[0], &|_, _| false).unwrap();
        assert_eq!((p.shown.as_str(), p.url.as_str()), ("that", format!("note:{}#^ab12cd", l.slug(id).unwrap()).as_str()));
        assert!(p.anchor.is_none(), "it had one");
    }

    #[::core::prelude::v1::test]
    fn backlinks_and_retitling() {
        let mut l = Library::new();
        let a = l.add_for_tests("Alpha", None);
        let b = l.add_for_tests("Beta", None);
        let slug = l.slug(a).unwrap().to_string();
        let mut x = Block::new(BlockId(1), BlockKind::Text);
        x.text = RichText::plain("see ");
        x.text.push("Alpha", learning_skills_core::Marks { link: Some(format!("note:{slug}")), ..Default::default() });
        x.text.push(" and ", Default::default());
        x.text.push("my alias", learning_skills_core::Marks { link: Some(format!("note:{slug}")), ..Default::default() });
        let mut y = Block::new(BlockId(2), BlockKind::Text);
        y.text = RichText::plain("old style [[Alpha]]");
        l.get_mut(b).unwrap().blocks = vec![x, y];
        let bl = backlinks(&l, a);
        assert_eq!(bl.len(), 2);
        assert_eq!((bl[0].title.as_str(), bl[0].block), ("Beta", BlockId(1)));
        assert!(backlinks(&l, b).is_empty());
        // A rename: the shown title follows, the alias stays.
        let blocks = &mut l.get_mut(b).unwrap().blocks;
        assert!(retitle_links(blocks, &slug, "Alpha", "Alef"));
        assert_eq!(blocks[0].text.text, "see Alef and my alias");
        assert_eq!(blocks[0].text.marks_at_run(5).link.as_deref(), Some(format!("note:{slug}").as_str()));
        assert!(!retitle_links(blocks, &slug, "Alpha", "Alef"), "nothing left to change");
    }
}

#[cfg(test)]
#[path = "paste_link_tests.rs"]
mod paste_link_tests;
