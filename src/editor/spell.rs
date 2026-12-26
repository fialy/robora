//! Spell checking in the note: which blocks are checked when, the wavy
//! lines, and the right-click menu.
//!
//! Only blocks that are drawn are checked: a block asks when its row is
//! laid out (`misspelled`), and the list lays out only the rows on screen.
//! What's asked for is checked on a background thread in batches, one at a
//! time (`spell_kick`, after each frame's layout). A block being typed in
//! waits until typing has paused for `PAUSE`; until then the marks it had
//! follow the edit (`spelling::carry`), so they don't jump or blink, and
//! the word the caret is in isn't marked while it's typed.
//!
//! Results depend on the text alone, so they're kept per block for its
//! text, and by text too: scrolling back, or undoing to text checked
//! before, costs nothing.

use super::Editor;
use super::{Copy, Cut, Paste};
use crate::design::menu::{EDGE, MenuItem, MenuSeparator, Popover};
use crate::spelling::{self, Issues};
use gpui::*;
use learning_skills_core::{BlockId, BlockKind, Pos, RichText, Sel};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The note's title, as a "block" of its own here.
pub(super) const TITLE: BlockId = BlockId(u64::MAX);
/// How long typing must pause before the block typed in is checked again.
const PAUSE: Duration = Duration::from_millis(350);
/// Blocks and bytes one batch carries, so a long note's first marks come
/// back soon.
const BATCH_BLOCKS: usize = 32;
const BATCH_BYTES: usize = 32 * 1024;
/// Texts whose results are remembered (by text); past it, it starts over.
const REMEMBERED: usize = 4096;
/// A table's results are gathered this long and drawn once: each batch
/// redrawing a whole large table cost more than the checking.
const GATHER: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct SpellState {
    /// What was found in each block, for the text it has now.
    found: RefCell<HashMap<BlockId, Found>>,
    /// Results by text (`text_key`), whatever block it was in.
    by_text: RefCell<HashMap<u64, Issues>>,
    /// Blocks to check, in the order first asked.
    want: RefCell<Vec<Job>>,
    /// The blocks in `want`, with the text key queued: asking again for
    /// the same text is a lookup, not a scan of the queue (every block is
    /// asked for on every frame until it's checked).
    queued: RefCell<HashMap<BlockId, u64>>,
    /// A batch (or the pause before one) is under way.
    busy: Cell<bool>,
    /// A redraw is booked for table cells' results gathered (`GATHER`).
    gathering: Cell<bool>,
    /// The block typed in last, the caret then, and when, by the app's
    /// clock (`None` until `spell_kick`, after that frame, reads it).
    typing: Cell<Option<(BlockId, usize, Option<Instant>)>>,
    /// Bumped when another note is shown: a batch for the last one only
    /// feeds `by_text`.
    generation: Cell<u64>,
    /// Words learned or ignored while the app runs: not marked again
    /// (the system checker knows them now too).
    dismissed: RefCell<HashSet<String>>,
    /// The right-click menu, while it's open.
    pub menu: Option<ContextMenu>,
    /// How many have been opened: each is a menu of its own, so one opened
    /// by a press that closed the last takes the keys and starts afresh.
    pub menus: u64,
}

/// A block's marks, for `text`.
struct Found {
    text: String,
    key: u64,
    issues: Issues,
    /// `issues` came from checking this text (else carried from older text).
    fresh: bool,
    /// This text was sent to be checked.
    asked: bool,
}

/// A block to check: masked on the checking thread.
struct Job {
    id: BlockId,
    key: u64,
    text: String,
    skip: Vec<Range<usize>>,
}

/// The right-click menu: where it opened, and the misspelled word under
/// the pointer, if any.
pub(super) struct ContextMenu {
    pub at: Point<Pixels>,
    pub word: Option<Misspelling>,
    /// Pressed in a table: its id, for the table's items.
    pub table: Option<BlockId>,
    /// Pressed on a link: what it opens, and the link as stored or
    /// written (for Copy link address). `marked`: a link mark (it can be
    /// edited or removed), not `[[…]]` or an address written out.
    pub link: Option<LinkUnder>,
    /// Pressed on a picture or a recording: its own menu instead.
    pub solid: Option<BlockId>,
}

#[derive(Clone)]
pub(super) struct LinkUnder {
    pub hit: super::render::LinkHit,
    pub address: String,
    pub marked: bool,
}

#[derive(Clone)]
pub(super) struct Misspelling {
    pub block: BlockId,
    pub range: Range<usize>,
    pub word: String,
    pub guesses: Vec<String>,
}

/// The title's marks and where its text was laid out, shared with the
/// Workspace, which draws the title (it's the list's first row, drawn from
/// inside the editor's own render, so it can't read the editor then).
#[derive(Clone, Default)]
pub struct TitleSpell {
    marks: Rc<RefCell<(String, Vec<Range<usize>>)>>,
    layout: Rc<RefCell<Option<TextLayout>>>,
}

impl TitleSpell {
    /// The wavy lines for the title showing `text`.
    pub fn marks_for(&self, text: &str) -> Vec<Range<usize>> {
        let m = self.marks.borrow();
        if m.0 == text { m.1.clone() } else { vec![] }
    }

    /// The title's text as drawn, for finding the word right-clicked.
    pub fn set_layout(&self, layout: TextLayout) {
        *self.layout.borrow_mut() = Some(layout);
    }
}

/// Whether a block of `kind` holds prose to check.
fn checked(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo { .. } | BlockKind::Quote
    )
}

/// Inline code and links, web addresses written out too: never checked.
pub(super) fn skipped(t: &RichText) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = t.spans().filter(|(_, m)| m.code || m.link.is_some()).map(|(r, _)| r).collect();
    out.extend(learning_skills_core::links::web_addresses(t));
    out.sort_by_key(|r| r.start);
    out
}

/// What results depend on: the text and what of it isn't checked.
fn text_key(text: &str, skip: &[Range<usize>]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    skip.hash(&mut h);
    h.finish()
}

impl Editor {
    /// The misspelled words of block `id` showing `text`, to draw. Asks
    /// for a check when what was found isn't for this text.
    pub(super) fn misspelled(&self, id: BlockId, kind: Option<&BlockKind>, text: &RichText) -> Vec<Range<usize>> {
        if self.read_only || !spelling::on() || text.text.is_empty() || kind.is_some_and(|k| !checked(k)) {
            return vec![];
        }
        let caret = self
            .core
            .sel
            .filter(|s| s.is_collapsed() && s.caret.block == id)
            .map(|s| s.caret.offset);
        let composing = self.marked.as_ref().is_some_and(|(b, _)| *b == id);
        let skip = skipped(text);
        let key = text_key(&text.text, &skip);
        let mut found = self.spell.found.borrow_mut();
        let f = found.entry(id).or_insert_with(|| Found {
            text: text.text.clone(),
            key,
            issues: vec![],
            fresh: false,
            asked: false,
        });
        if f.key != key {
            if f.text != text.text {
                f.issues = spelling::carry(&f.text, &text.text, &f.issues);
                if let Some(c) = caret {
                    self.spell.typing.set(Some((id, c, None)));
                }
            }
            (f.text, f.key, f.fresh, f.asked) = (text.text.clone(), key, false, false);
        }
        if !f.fresh
            && let Some(known) = self.spell.by_text.borrow().get(&key)
        {
            (f.issues, f.fresh) = (known.clone(), true);
        }
        if !f.fresh && !f.asked && !composing {
            let mut queued = self.spell.queued.borrow_mut();
            match queued.insert(id, key) {
                Some(k) if k == key => {}
                // A new text: its job is replaced, in its place.
                Some(_) => {
                    if let Some(j) = self.spell.want.borrow_mut().iter_mut().find(|j| j.id == id) {
                        *j = Job { id, key, text: text.text.clone(), skip };
                    }
                }
                None => self.spell.want.borrow_mut().push(Job { id, key, text: text.text.clone(), skip }),
            }
        }
        // Not the word being typed.
        let typing = self.spell.typing.get().filter(|(b, at, _)| *b == id && Some(*at) == caret).map(|(_, at, _)| at);
        self.shown(f)
            .filter(|r| !typing.is_some_and(|c| r.start <= c && c <= r.end))
            .collect()
    }

    /// The marks of `f` worth drawing: words not learned or ignored.
    fn shown<'a>(&'a self, f: &'a Found) -> impl Iterator<Item = Range<usize>> + 'a {
        let dismissed = self.spell.dismissed.borrow();
        let keep: Vec<bool> = f
            .issues
            .iter()
            .map(|(r, _)| f.text.get(r.clone()).is_some_and(|w| !dismissed.contains(w)))
            .collect();
        f.issues.iter().zip(keep).filter(|(_, k)| *k).map(|((r, _), _)| r.clone())
    }

    /// The title's marks, for the Workspace to draw (row 0 is laid out
    /// first, from `list_row`).
    pub(super) fn update_title_marks(&self) {
        let title = &self.core.doc.title;
        let marks = self.misspelled(TITLE, None, title);
        *self.title_spell.marks.borrow_mut() = (title.text.clone(), marks);
    }

    /// Another note is shown: what was found goes (block ids are per
    /// note); results by text stay.
    pub(super) fn spell_reset(&mut self) {
        self.spell.found.get_mut().clear();
        self.spell.want.get_mut().clear();
        self.spell.queued.get_mut().clear();
        self.spell.typing.set(None);
        self.spell.generation.set(self.spell.generation.get() + 1);
        self.spell.menu = None;
    }

    /// Sends what waits to be checked, unless a batch is under way (its end
    /// sends the next) or typing hasn't paused yet. Called after each
    /// frame's layout.
    pub(super) fn spell_kick(&mut self, cx: &mut Context<Self>) {
        // The executor's clock, not `Instant::now()`: in a test it's the
        // test's, so the check lands at the same moment every run.
        let now = cx.background_executor().now();
        if let Some((id, c, None)) = self.spell.typing.get() {
            self.spell.typing.set(Some((id, c, Some(now))));
        }
        if self.spell.busy.get() || self.spell.want.borrow().is_empty() || !spelling::on() {
            return;
        }
        if let Some((id, _, Some(at))) = self.spell.typing.get()
            && now.saturating_duration_since(at) < PAUSE
            && self.spell.queued.borrow().contains_key(&id)
        {
            // Look again once typing has paused (the block's text by then).
            self.spell.busy.set(true);
            let wait = PAUSE - now.saturating_duration_since(at);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |ed, cx| {
                    ed.spell.busy.set(false);
                    ed.spell_kick(cx);
                });
            })
            .detach();
            return;
        }
        let jobs: Vec<Job> = {
            let mut want = self.spell.want.borrow_mut();
            let (mut n, mut bytes) = (0, 0);
            while n < want.len() && n < BATCH_BLOCKS && (n == 0 || bytes + want[n].text.len() <= BATCH_BYTES) {
                bytes += want[n].text.len();
                n += 1;
            }
            let jobs: Vec<Job> = want.drain(..n).collect();
            let mut queued = self.spell.queued.borrow_mut();
            for j in &jobs {
                queued.remove(&j.id);
            }
            jobs
        };
        {
            let mut found = self.spell.found.borrow_mut();
            for j in &jobs {
                if let Some(f) = found.get_mut(&j.id).filter(|f| f.key == j.key) {
                    f.asked = true;
                }
            }
        }
        let generation = self.spell.generation.get();
        self.spell.busy.set(true);
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    jobs.into_iter()
                        .map(|j| {
                            let issues = spelling::check(&spelling::mask(&j.text, &j.skip));
                            (j, issues)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |ed, cx| {
                ed.spell.busy.set(false);
                let cells = ed.only_cells(&done);
                ed.spell_store(done, generation);
                if cells {
                    // Gathered: one redraw shortly, the next batch now
                    // (the cells were all asked for when the table drew).
                    ed.spell_redraw_soon(cx);
                    ed.spell_kick(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether every job in `done` is a table cell's.
    fn only_cells(&self, done: &[(Job, Issues)]) -> bool {
        let cells: HashSet<BlockId> = self
            .core
            .doc
            .blocks
            .iter()
            .filter_map(|b| if let BlockKind::Table(t) = &b.kind { Some(t) } else { None })
            .flat_map(|t| t.rows.iter().flatten().map(|c| c.id))
            .collect();
        !done.is_empty() && done.iter().all(|(j, _)| cells.contains(&j.id))
    }

    /// One redraw after `GATHER`, however many batches land meanwhile.
    fn spell_redraw_soon(&self, cx: &mut Context<Self>) {
        if self.spell.gathering.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHER).await;
            let _ = this.update(cx, |ed, cx| {
                ed.spell.gathering.set(false);
                cx.notify();
            });
        })
        .detach();
    }

    fn spell_store(&mut self, done: Vec<(Job, Issues)>, generation: u64) {
        let by_text = self.spell.by_text.get_mut();
        if by_text.len() > REMEMBERED {
            by_text.clear();
        }
        let current = generation == self.spell.generation.get();
        let found = self.spell.found.get_mut();
        for (j, issues) in done {
            by_text.insert(j.key, issues.clone());
            let Some(f) = found.get_mut(&j.id).filter(|_| current) else { continue };
            if f.key == j.key {
                (f.issues, f.fresh) = (issues, true);
            } else if f.text != j.text {
                // Typed on meanwhile: these marks, where they are now,
                // until it's checked again.
                f.issues = spelling::carry(&j.text, &f.text, &issues);
            }
        }
    }

    /// For the tests: bytes `r` of block `id` are marked as misspelt,
    /// without asking the system's checker.
    #[cfg(test)]
    pub(super) fn mark_misspelt(&mut self, id: BlockId, r: Range<usize>) {
        let Some(b) = self.core.doc.blocks.iter().find(|b| b.id == id) else { return };
        let key = text_key(&b.text.text, &skipped(&b.text));
        let issues = vec![(r, spelling::Kind::Spelling)];
        self.spell.by_text.get_mut().insert(key, issues.clone());
        self.spell.found.get_mut().insert(id, Found { text: b.text.text.clone(), key, issues, fresh: true, asked: true });
    }

    /// The marked word at `offset` of block `id`, with its corrections.
    fn misspelling_at(&self, id: BlockId, offset: usize) -> Option<Misspelling> {
        if self.read_only || !spelling::on() {
            return None;
        }
        let text = if id == TITLE {
            self.core.doc.title.clone()
        } else {
            self.core.doc.blocks.iter().find(|b| b.id == id)?.text.clone()
        };
        let range = {
            let found = self.spell.found.borrow();
            let f = found.get(&id).filter(|f| f.text == text.text)?;
            self.shown(f).find(|r| r.start <= offset && offset <= r.end)?
        };
        let word = text.text.get(range.clone())?.to_string();
        let masked = spelling::mask(&text.text, &skipped(&text));
        let guesses = spelling::guesses(&masked, range.clone());
        Some(Misspelling { block: id, range, word, guesses })
    }

    /// A right press in the note: on a marked word, the word is selected
    /// and the menu offers its corrections; inside the selection, it's
    /// kept; elsewhere the word under the pointer is selected.
    pub(super) fn on_right_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return self.message_right_press(ev, window, cx);
        }
        window.focus(&self.focus, cx);
        self.marked = None;
        super::link_preview::close_for_menu(window, cx);
        // On a picture or a recording: it's selected, and its own menu
        // opens.
        if let Some(id) = self.picture_at(ev.position).or_else(|| self.clip_at(ev.position)) {
            self.core.set_sel(Sel::caret(Pos { block: id, offset: 0 }));
            self.open_menu(ContextMenu { at: ev.position, word: None, table: None, link: None, solid: Some(id) }, cx);
            return;
        }
        // Nothing laid out to hit (an empty note): the menu all the same,
        // with the caret as it is.
        let Some((pos, _)) = self.hit(ev.position) else {
            self.open_menu(ContextMenu { at: ev.position, word: None, table: None, link: None, solid: None }, cx);
            return;
        };
        let was = self.core.sel;
        let word = self.misspelling_at(pos.block, pos.offset);
        let cell = self.core.cell_at(pos.block);
        let table = cell.map(|a| self.core.doc.blocks[a.table].id);
        // In the selected cells: they stay selected.
        let in_cells = cell.zip(self.core.cells_rect()).is_some_and(|(a, (ti, rr, cc))| a.table == ti && rr.contains(&a.row) && cc.contains(&a.col));
        // On a link: the whole link is selected, for Edit and Remove.
        let link = if word.is_none() { self.link_under(pos).or_else(|| self.web_address_under(ev.position)) } else { None };
        if let Some((_, Some(r))) = &link {
            self.core.set_sel(Sel { anchor: Pos { block: pos.block, offset: r.start }, caret: Pos { block: pos.block, offset: r.end } });
        } else if in_cells && word.is_none() {
        } else if let Some(m) = &word {
            self.core.set_sel(Sel {
                anchor: Pos { block: m.block, offset: m.range.start },
                caret: Pos { block: m.block, offset: m.range.end },
            });
        } else if !self.core.sel.is_some_and(|s| !s.is_collapsed() && selection_holds(&self.core, s, pos)) {
            // Outside the selection: the word under the pointer (as
            // TextEdit does), so the menu acts on it; on a space or
            // punctuation, just the caret.
            let word = self.core.text_of(pos.block).map(|t| {
                let (a, b) = learning_skills_core::editor::word_at(&t.text, pos.offset);
                (a, b, t.text[a..b].chars().any(char::is_alphanumeric))
            });
            match word {
                Some((a, b, true)) => self.core.set_sel(Sel { anchor: Pos { block: pos.block, offset: a }, caret: Pos { block: pos.block, offset: b } }),
                _ => self.core.set_sel(Sel::caret(pos)),
            }
        }
        // A selection this press made has no format bar, also not once the
        // menu has closed. One that was there already keeps its own.
        let ends = |s: Sel| [(s.anchor, s.caret), (s.caret, s.anchor)];
        if !self.core.sel.zip(was).is_some_and(|(now, was)| ends(was).contains(&(now.anchor, now.caret))) {
            self.format_bar_hide();
        }
        self.open_menu(ContextMenu { at: ev.position, word, table, link: link.map(|(l, _)| l), solid: None }, cx);
    }

    /// The link at `pos`: what it opens and its address, and for a link
    /// mark the whole run it covers.
    pub(super) fn link_under(&self, pos: Pos) -> Option<(LinkUnder, Option<Range<usize>>)> {
        let hit = self.link_hit(pos.block, pos.offset)?;
        let text = self.core.text_of(pos.block)?;
        let mark = text
            .spans()
            .find(|(r, m)| r.start <= pos.offset && pos.offset < r.end && m.link.is_some())
            .and_then(|(_, m)| m.link.clone());
        let Some(url) = mark else {
            let address = match &hit {
                super::render::LinkHit::Wiki(t) | super::render::LinkHit::Url(t) => t.clone(),
            };
            return Some((LinkUnder { hit, address, marked: false }, None));
        };
        // The run: every touching span with the same link.
        let spans: Vec<(Range<usize>, bool)> = text.spans().map(|(r, m)| (r, m.link.as_deref() == Some(url.as_str()))).collect();
        let i = spans.iter().position(|(r, _)| r.start <= pos.offset && pos.offset < r.end)?;
        let mut a = i;
        while a > 0 && spans[a - 1].1 {
            a -= 1;
        }
        let mut b = i;
        while b + 1 < spans.len() && spans[b + 1].1 {
            b += 1;
        }
        Some((LinkUnder { hit, address: url, marked: true }, Some(spans[a].0.start..spans[b].0.end)))
    }

    /// The web address written out at `p`, and where it is.
    pub(super) fn web_address_under(&self, p: Point<Pixels>) -> Option<(LinkUnder, Option<Range<usize>>)> {
        let (address, r) = self.web_address_at(p)?;
        Some((LinkUnder { hit: super::render::LinkHit::Url(address.clone()), address, marked: false }, Some(r)))
    }

    /// A link row picked: open it here, in a new tab, or to the right.
    pub(super) fn open_link_from_menu(&mut self, hit: &super::render::LinkHit, how: super::LinkOpen, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.follow_link(hit.clone(), how, cx);
    }

    /// A right press on the title: the menu for the marked word under it.
    pub(super) fn on_title_right_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.title_spell.layout.borrow().clone();
        let Some(ix) = layout.and_then(|l| l.index_for_position(ev.position).ok()) else { return };
        let Some(m) = self.misspelling_at(TITLE, ix) else { return };
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.open_menu(ContextMenu { at: ev.position, word: Some(m), table: None, link: None, solid: None }, cx);
    }

    /// The right-click menu closes (a row the app gave it was picked).
    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        self.close_menu(cx);
    }

    pub(super) fn open_menu(&mut self, menu: ContextMenu, cx: &mut Context<Self>) {
        self.spell.menu = Some(menu);
        self.spell.menus += 1;
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.spell.menu.take().is_some() {
            cx.notify();
        }
    }

    /// A correction picked: it replaces the word, as one undo step.
    fn correct(&mut self, m: &Misspelling, with: &str, cx: &mut Context<Self>) {
        self.spell.menu = None;
        if m.block == TITLE {
            if self.core.doc.title.text.get(m.range.clone()) == Some(m.word.as_str()) {
                self.core.replace_in_title(m.range.clone(), with);
            }
        } else if self.core.doc.blocks.iter().any(|b| b.id == m.block && b.text.text.get(m.range.clone()) == Some(m.word.as_str())) {
            self.core.replace_as_step(m.block, m.range.clone(), with);
            self.reveal = Some(0);
        }
        cx.notify();
    }

    /// "Learn spelling" / "Ignore": the word isn't marked again.
    fn dismiss(&mut self, word: &str, learn: bool, cx: &mut Context<Self>) {
        self.spell.menu = None;
        if learn {
            spelling::learn(word);
        } else {
            spelling::ignore(word);
        }
        self.spell.dismissed.get_mut().insert(word.to_string());
        cx.notify();
    }

    /// "Copy Link to Block", greyed with no block under the caret to link
    /// to (a new, empty note).
    pub(crate) fn block_link_item(&self, cx: &mut Context<Self>) -> MenuItem {
        let block = self.core.sel.is_some_and(|s| self.core.text_of(s.caret.block).is_some());
        MenuItem::new("ctx-copy-block-link", "Copy Link to Block").disabled(!block).on_click(cx.listener(|ed, _, _, cx| {
            ed.close_menu(cx);
            ed.copy_block_link(cx);
        }))
    }

    /// The right-click menu, while it's open: corrections, Learn spelling
    /// and Ignore for a marked word, then Cut, Copy and Paste.
    /// "Ask About Selection", beside the note's rows: off with nothing
    /// selected, or in the title.
    pub(crate) fn ask_selection_item(&self, in_title: bool, cx: &mut Context<Self>) -> MenuItem {
        MenuItem::new("ctx-ask-selection", "Ask About Selection")
            .icon("message-circle")
            .key(crate::shortcuts::key_of(&super::AskAboutSelection, cx))
            .disabled(in_title || self.selection_for_ai().is_none())
            .on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                ed.ask_about_selection(cx);
            }))
    }

    pub(super) fn context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.spell.menu.as_ref()?;
        if self.read_only {
            return Some(self.message_menu(menu, cx));
        }
        if let Some(id) = menu.solid {
            return self.picture_menu(id, menu.at, cx).or_else(|| self.clip_menu(id, menu.at, cx));
        }
        let has_sel = self.core.sel.is_some_and(|s| !s.is_collapsed()) || self.core.cells.is_some();
        let mut pop = Popover::new(("editor-context-menu", self.spell.menus))
            .on_dismiss(cx.listener(|ed, _: &(), _, cx| ed.close_menu(cx)))
            // Presses inside stay in the menu.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if let Some(m) = &menu.word {
            if m.guesses.is_empty() {
                pop = pop.child(MenuItem::new("spell-none", "No guesses").disabled(true));
            }
            for (i, g) in m.guesses.iter().enumerate() {
                let (m, g2) = (m.clone(), g.clone());
                pop = pop.child(
                    MenuItem::new(("spell-guess", i), g.clone())
                        .on_click(cx.listener(move |ed, _, _, cx| ed.correct(&m, &g2, cx))),
                );
            }
            pop = pop.child(MenuSeparator::new());
            let w = m.word.clone();
            pop = pop.child(
                MenuItem::new("spell-learn", "Learn Spelling").on_click(cx.listener(move |ed, _, _, cx| ed.dismiss(&w, true, cx))),
            );
            let w = m.word.clone();
            pop = pop.child(MenuItem::new("spell-ignore", "Ignore").on_click(cx.listener(move |ed, _, _, cx| ed.dismiss(&w, false, cx))));
            pop = pop.child(MenuSeparator::new());
        }
        let in_title = menu.word.as_ref().is_some_and(|m| m.block == TITLE);
        // On a link: its rows, after spelling, before Cut.
        if let Some(l) = menu.link.clone() {
            use super::LinkOpen;
            let note = matches!(l.hit, super::render::LinkHit::Wiki(_));
            let open = |key: &'static str, label: &'static str, how: LinkOpen, cx: &mut Context<Self>| {
                let hit = l.hit.clone();
                MenuItem::new(key, label).on_click(cx.listener(move |ed, _, _, cx| ed.open_link_from_menu(&hit, how, cx)))
            };
            pop = pop.child(open("ctx-link-open", "Open", LinkOpen::Here, cx)).children(super::link_open::browser_row("ctx-link-browser", &l.hit, cx));
            if note {
                pop = pop
                    .child(open("ctx-link-open-tab", "Open in New Tab", LinkOpen::Background, cx))
                    .child(open("ctx-link-open-right", "Open to the Right", LinkOpen::ToTheRight, cx));
                let (hit, at) = (l.hit.clone(), menu.at);
                pop = pop.child(MenuItem::new("ctx-link-preview", "Preview").on_click(cx.listener(move |ed, _, window, cx| {
                    ed.close_menu(cx);
                    ed.preview_hit(hit.clone(), at, window, cx);
                })));
            }
            let address = l.address.clone();
            pop = pop.child(MenuItem::new("ctx-link-copy", "Copy Link Address").on_click(cx.listener(move |ed, _, _, cx| {
                ed.close_menu(cx);
                cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
            })));
            if l.marked {
                pop = pop
                    .child(MenuItem::new("ctx-link-edit", "Edit Link\u{2026}").on_click(cx.listener(|ed, _, window, cx| {
                        ed.close_menu(cx);
                        ed.open_link_field(window, cx);
                    })))
                    .child(MenuItem::new("ctx-link-remove", "Remove Link").on_click(cx.listener(|ed, _, _, cx| {
                        ed.close_menu(cx);
                        ed.core.set_link(None);
                        cx.notify();
                    })));
            }
            pop = pop.child(MenuSeparator::new());
        }
        // Undo and Redo, as ⌘Z and ⇧⌘Z do (the read-only views have
        // their own menu, without them).
        pop = pop
            .child(MenuItem::new("ctx-undo", "Undo").key(crate::shortcuts::key_of(&super::Undo, cx)).disabled(!self.core.can_undo()).on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                ed.history_step(false, cx);
            })))
            .child(MenuItem::new("ctx-redo", "Redo").key(crate::shortcuts::key_of(&super::Redo, cx)).disabled(!self.core.can_redo()).on_click(cx.listener(|ed, _, _, cx| {
                ed.close_menu(cx);
                ed.history_step(true, cx);
            })))
            .child(MenuSeparator::new());
        pop = pop
            .child(
                MenuItem::new("ctx-cut", "Cut").disabled(!has_sel || in_title).on_click(cx.listener(|ed, _, window, cx| {
                    ed.close_menu(cx);
                    window.dispatch_action(Box::new(Cut), cx);
                })),
            )
            .child(
                MenuItem::new("ctx-copy", "Copy").disabled(!has_sel || in_title).on_click(cx.listener(|ed, _, window, cx| {
                    ed.close_menu(cx);
                    window.dispatch_action(Box::new(Copy), cx);
                })),
            )
            .child(MenuItem::new("ctx-paste", "Paste").disabled(in_title).on_click(cx.listener(|ed, _, window, cx| {
                ed.close_menu(cx);
                window.dispatch_action(Box::new(Paste), cx);
            })));
        // Format ▸: the format bar's own items, then Turn into ▸.
        if !in_title {
            use super::format_bar::{MARKS, TURNS};
            let has_text = self.core.sel.is_some_and(|s| !s.is_collapsed());
            let mut rows: Vec<AnyElement> = MARKS
                .iter()
                .map(|m| {
                    let key = m.key;
                    MenuItem::new(SharedString::from(format!("ctx-format-{}", m.name)), m.label)
                        .checked(has_text && self.core.has_mark(m.has))
                        .icon(m.name)
                        .key(crate::shortcuts::key_of((m.action)().as_ref(), cx))
                        .disabled(!has_text)
                        .on_click(cx.listener(move |ed, _, window, cx| {
                            ed.close_menu(cx);
                            // The menu has the keys: the note takes them back first.
                            window.focus(&ed.focus, cx);
                            ed.format_with(key, window, cx);
                        }))
                        .into_any_element()
                })
                .collect();
            let turns: Vec<AnyElement> = TURNS
                .into_iter()
                .enumerate()
                .map(|(i, (name, label, key))| {
                    MenuItem::new(SharedString::from(format!("ctx-turn-{i}")), label)
                        .icon(name)
                        .on_click(cx.listener(move |ed, _, window, cx| {
                            ed.close_menu(cx);
                            // The menu has the keys: the note takes them back first.
                            window.focus(&ed.focus, cx);
                            ed.format_with(key, window, cx);
                        }))
                        .into_any_element()
                })
                .collect();
            rows.push(MenuSeparator::new().into_any_element());
            rows.push(MenuItem::new("ctx-format-turn", "Turn Into").icon("type").submenu(turns).into_any_element());
            pop = pop.child(MenuSeparator::new()).child(MenuItem::new("ctx-format", "Format").submenu(rows));
            // On a link its own rows stand in for Add Link….
            if !menu.link.as_ref().is_some_and(|l| l.marked) {
                pop = pop.child(MenuItem::new("ctx-add-link", "Add Link\u{2026}").disabled(!has_text).on_click(cx.listener(|ed, _, window, cx| {
                    ed.close_menu(cx);
                    ed.open_link_field(window, cx);
                })));
            }
        }
        if !in_title && super::wikilink::index().current.is_some() {
            pop = pop.child(MenuSeparator::new()).child(self.block_link_item(cx));
        }
        // The note's own rows (New Child, the AI lock's), from the app,
        // with Ask About Selection beside them.
        if let Some(rows) = self.note_menu.clone() {
            let rows = rows(cx);
            if !rows.is_empty() {
                pop = pop.child(MenuSeparator::new()).children(rows).child(self.ask_selection_item(in_title, cx));
            }
        }
        if let Some(id) = menu.table
            && let Some(t) = self.core.doc.blocks.iter().find(|b| b.id == id).and_then(|b| match &b.kind {
                BlockKind::Table(t) => Some(t),
                _ => None,
            })
        {
            use super::table::TableAct;
            let act = |key: &'static str, label: &'static str, a: TableAct, cx: &mut Context<Self>| {
                MenuItem::new(key, label).destructive(a == TableAct::Delete).on_click(cx.listener(move |ed, _, _, cx| {
                    ed.close_menu(cx);
                    ed.table_act(id, a, cx);
                }))
            };
            pop = pop
                .child(MenuSeparator::new())
                .child(act("ctx-table-header", if t.header { "Header Row Off" } else { "Header Row On" }, TableAct::ToggleHeader, cx))
                .child(act("ctx-table-even", "Distribute Columns Evenly", TableAct::Distribute, cx))
                .child(act("ctx-table-md", "Copy Table as Markdown", TableAct::CopyMarkdown, cx))
                .child(MenuSeparator::new())
                .child(act("ctx-table-delete", "Delete Table", TableAct::Delete, cx));
        }
        Some(
            deferred(anchored().position(menu.at).snap_to_window_with_margin(px(EDGE)).child(pop))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

/// Whether `pos` is inside the (non-empty) selection `s`.
fn selection_holds(core: &learning_skills_core::Core, s: Sel, pos: Pos) -> bool {
    let ix = |p: Pos| core.doc.blocks.iter().position(|b| b.id == p.block).map(|i| (i, p.offset));
    let (Some(a), Some(c), Some(p)) = (ix(s.anchor), ix(s.caret), ix(pos)) else { return false };
    let (lo, hi) = if a <= c { (a, c) } else { (c, a) };
    lo <= p && p <= hi
}

#[cfg(test)]
mod tests {
    use super::{checked, skipped, text_key};
    use learning_skills_core::{BlockKind, Marks, RichText};

    #[::core::prelude::v1::test]
    fn code_blocks_and_links_are_not_checked() {
        assert!(checked(&BlockKind::Text));
        assert!(checked(&BlockKind::Heading { level: 2 }));
        assert!(checked(&BlockKind::Todo { done: false }));
        assert!(!checked(&BlockKind::Code { lang: None }));
        let mut t = RichText::plain("see ");
        t.push("cdoe", Marks { code: true, ..Marks::default() });
        t.push(" here", Marks::default());
        assert_eq!(skipped(&t), vec![4..8]);
        // turning a word into code asks for a new check
        assert_ne!(text_key(&t.text, &skipped(&t)), text_key(&t.text, &[]));
    }
}

impl Editor {
    /// Whether a right-click menu is open in this editor (tests outside
    /// `editor`).
    #[cfg(test)]
    pub(crate) fn menu_open(&self) -> bool {
        self.spell.menu.is_some()
    }

    /// The blocks waiting for a check, in order (tests).
    #[cfg(test)]
    pub(crate) fn queued(&self) -> Vec<BlockId> {
        self.spell.want.borrow().iter().map(|j| j.id).collect()
    }

    /// How many blocks have results for the text they show (tests).
    #[cfg(test)]
    pub(crate) fn checked_blocks(&self) -> usize {
        self.spell.found.borrow().values().filter(|f| f.fresh).count()
    }

    /// The texts waiting for a check, in order (tests).
    #[cfg(test)]
    pub(crate) fn queued_texts(&self) -> Vec<String> {
        self.spell.want.borrow().iter().map(|j| j.text.clone()).collect()
    }
}
