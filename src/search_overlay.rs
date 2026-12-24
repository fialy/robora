//! The ⌘K / ⌘P search: a card over the window, the query field on top,
//! results on the left and the selected note's preview on the right.
//!
//! The query is a [`TextField`] (caret, selection, paste, input methods,
//! undo); ↑ ↓ move the selection instead of its caret, Return opens the
//! selected note, Esc closes (the keys, Vim's too: `list_keys`). An empty query lists the notes opened last.
//! The matched words are marked in titles and snippets.
//!
//! The state is a [`Search`], kept by a [`SearchHost`] (the Workspace), so
//! the overlay is drawn and tested without the rest of the app.

use crate::design::text_field::{TextField, TextFieldEvent};
use crate::design::{Pointer, color, dialog, icon};
use crate::list_keys::{Does, ListKeys, Step};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::search::{match_ranges, query_words};
use crate::editor::{Editor, EditorEvent};
use learning_skills_core::{DocId, Library, Pos};
use std::ops::Range;

pub use learning_skills_core::search::{SearchHit, SearchIndex, title_tier};
#[cfg(test)]
use learning_skills_core::search::run_search;
use learning_skills_core::search::{Scope, run_search_in};

/// Where the notes opened last are kept (note ids, newest first).
pub const RECENT_KEY: &str = "search.recent";
/// How many recent notes are kept, and how many an empty query lists.
const RECENT_KEPT: usize = 20;
const RECENT_SHOWN: usize = 8;
const RESULTS_LIMIT: usize = 60;
/// How long the selection rests before the preview follows it.
pub const PREVIEW_WAIT: std::time::Duration = std::time::Duration::from_millis(80);

/// The results list's width beside the preview. The card's size, and
/// the window width below which the preview is hidden, are
/// `design::dialog`'s.
const RESULTS_W: f32 = 380.;

/// The notes opened last, newest first, without repeats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent(Vec<DocId>);

impl Recent {
    /// `id` was opened: it goes first.
    pub fn push(&mut self, id: DocId) {
        self.0.retain(|&d| d != id);
        self.0.insert(0, id);
        self.0.truncate(RECENT_KEPT);
    }

    #[cfg(test)]
    pub fn ids(&self) -> Vec<DocId> {
        self.0.clone()
    }

    /// As saved in meta: ids joined by commas. Anything else is skipped.
    pub fn from_meta(s: &str) -> Self {
        let mut r = Self::default();
        for id in s.split(',').filter_map(|p| p.trim().parse::<u64>().ok()).rev() {
            r.push(DocId(id));
        }
        r
    }

    pub fn to_meta(&self) -> String {
        self.0.iter().map(|d| d.0.to_string()).collect::<Vec<_>>().join(",")
    }

    /// The first `n` that are still in `lib`, as result rows.
    fn hits(&self, lib: &Library, n: usize) -> Vec<SearchHit> {
        self.0
            .iter()
            .filter(|&&id| lib.contains(id))
            .take(n)
            .map(|&id| SearchHit { id, title: title_of(lib, id), path: path_of(lib, id), snippet: String::new() })
            .collect()
    }
}

fn title_of(lib: &Library, id: DocId) -> String {
    let t = lib
        .get(id)
        .map(|d| learning_skills_core::format::markdown::strip_markdown(&d.title.text))
        .unwrap_or_default();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// The titles above `id`, "Projects / Rust".
fn path_of(lib: &Library, id: DocId) -> String {
    let mut path = Vec::new();
    let mut a = lib.parent(id);
    while let Some(x) = a {
        path.push(title_of(lib, x));
        a = lib.parent(x);
    }
    path.reverse();
    path.join(" / ")
}

/// The search's state, kept by its host.
pub struct Search {
    pub open: bool,
    pub field: Entity<TextField>,
    keys: ListKeys,
    pub results: Vec<SearchHit>,
    /// The query's words, as the search matched them: what's marked.
    words: Vec<String>,
    index: SearchIndex,
    /// The selected row.
    pub cursor: usize,
    scroll: ScrollHandle,
    pub recent: Recent,
    /// Titles only (Vim's `␣sf`), till it's opened the usual way.
    pub titles_only: bool,
    /// Where the pointer last moved over a row. A move event at the same
    /// place (the list scrolled under a resting pointer) doesn't select.
    pointer: Option<Point<Pixels>>,
    /// The preview: one read-only editor, kept while the app runs.
    pub(crate) preview: Entity<Editor>,
    /// The note the preview shows, and the words marked in it.
    pub(crate) shown: Option<DocId>,
    shown_words: Vec<String>,
    /// The preview's wait for its next turn, in a burst of changes.
    wait: Option<Task<()>>,
    /// When a change (a move, a key typed) last showed its note (the
    /// executor's clock, which tests move): the next waits until
    /// `PREVIEW_WAIT` after it.
    shown_at: Option<std::time::Instant>,
}

impl Search {
    /// The field shows `query`, the last search. Call [`watch`] once a
    /// window is there.
    pub fn new(query: &str, cx: &mut App) -> Self {
        let field = cx.new(|cx| {
            let mut f = TextField::new(cx).placeholder("Search notes\u{2026}");
            f.set_style(15., 22., FontWeight::NORMAL, cx);
            f.set_text(query, cx);
            f
        });
        let keys = ListKeys::new(&field, cx);
        Self {
            open: false,
            field,
            keys,
            results: Vec::new(),
            words: Vec::new(),
            index: SearchIndex::default(),
            cursor: 0,
            scroll: ScrollHandle::new(),
            recent: Recent::default(),
            titles_only: false,
            pointer: None,
            preview: cx.new(Editor::preview),
            shown: None,
            shown_words: Vec::new(),
            wait: None,
            shown_at: None,
        }
    }

    /// Search titles only, or titles and text; the field says which.
    pub fn set_titles_only(&mut self, on: bool, cx: &mut App) {
        self.titles_only = on;
        let says = if on { "Search titles\u{2026}" } else { "Search notes\u{2026}" };
        self.field.update(cx, |f, cx| f.set_placeholder(says, cx));
    }

    pub fn query(&self, cx: &App) -> String {
        self.field.read(cx).query().to_string()
    }

    /// Search again for the field's text; the first row selected.
    fn refresh(&mut self, lib: &Library, cx: &App) {
        #[cfg(test)]
        REFRESHED.set(REFRESHED.get() + 1);
        let q = self.query(cx);
        self.words = query_words(&q);
        self.results = if self.words.is_empty() {
            self.recent.hits(lib, RECENT_SHOWN)
        } else {
            let scope = if self.titles_only { Scope::Titles } else { Scope::All };
            run_search_in(lib, &mut self.index, &q, RESULTS_LIMIT, scope)
        };
        self.cursor = 0;
        self.scroll.scroll_to_item(0);
    }
}

/// What the overlay needs of the view that keeps it.
pub trait SearchHost: Sized + 'static {
    fn search(&self) -> &Search;
    fn library<'a>(&'a self, cx: &'a App) -> &'a Library;
    /// Both at once, for searching.
    fn search_parts<'a>(&'a mut self, cx: &'a App) -> (&'a Library, &'a mut Search);
    /// Open the note picked (the search is closed already).
    fn open_hit(&mut self, id: DocId, window: &mut Window, cx: &mut Context<Self>);
    /// The search closed without opening a note.
    fn search_closed(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    /// Vim keys are on.
    fn vim(&self, _cx: &App) -> bool {
        false
    }
    /// The query was edited.
    fn query_changed(&mut self, _cx: &mut Context<Self>) {}
    /// Open the note pressed in the preview, at `at` if it's known; as
    /// Return does otherwise.
    fn open_hit_at(&mut self, id: DocId, _at: Option<Pos>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_hit(id, window, cx);
    }

    fn search_mut(&mut self) -> &mut Search;
}

impl Search {
    /// The query's words, as last searched.
    pub(crate) fn words(&self) -> &[String] {
        &self.words
    }
}

#[cfg(test)]
thread_local! {
    /// How often the results were set, for the tests.
    pub(crate) static REFRESHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How often the preview was given a note's blocks.
    pub(crate) static PREVIEW_SET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The field's Return, Esc and edits, to the host, and `jk` to the list.
/// Once, with the window.
pub fn watch<H: SearchHost>(s: &Search, window: &mut Window, cx: &mut Context<H>) -> Subscription {
    let (field, jk) = (s.field.clone(), s.keys.watch(window, cx));
    let pressed = cx.subscribe_in(&s.preview, window, |h: &mut H, _, ev: &EditorEvent, window, cx| {
        if let EditorEvent::PreviewOpen(at) = ev {
            open_previewed(h, *at, window, cx);
        }
    });
    let events = cx.subscribe_in(&field, window, |h: &mut H, _, ev: &TextFieldEvent, window, cx| match ev {
        TextFieldEvent::Submit { .. } => open_selected(h, window, cx),
        TextFieldEvent::Cancel => close_search(h, window, cx),
        TextFieldEvent::Changed => {
            let (lib, s) = h.search_parts(cx);
            s.refresh(lib, cx);
            h.query_changed(cx);
            follow_change(h, cx);
            cx.notify();
        }
    });
    Subscription::join(Subscription::join(events, jk), pressed)
}

/// Open the overlay: the last search selected (typing replaces it), its
/// results listed, the field focused.
pub fn open_search<H: SearchHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let s = h.search_mut();
    s.open = true;
    s.pointer = None;
    s.field.update(cx, |f, cx| f.select_all(cx));
    let (lib, s) = h.search_parts(cx);
    s.refresh(lib, cx);
    let focus = s.field.focus_handle(cx);
    window.focus(&focus, cx);
    let s = h.search_mut();
    s.wait = None;
    s.shown_at = None;
    show_selected(h, cx);
    cx.notify();
}

/// The open search's query set to `q`, and its results for it (the AI's
/// "search for …"). Where the keys go isn't changed.
pub fn set_query<H: SearchHost>(h: &mut H, q: &str, cx: &mut Context<H>) {
    h.search_mut().field.update(cx, |f, cx| f.set_text(q, cx));
    let (lib, s) = h.search_parts(cx);
    s.refresh(lib, cx);
    follow_change(h, cx);
    cx.notify();
}

pub fn close_search<H: SearchHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    h.search_mut().open = false;
    forget_preview(h, cx);
    h.search_closed(window, cx);
    cx.notify();
}

fn open_selected<H: SearchHost>(h: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let s = h.search_mut();
    let Some(id) = s.results.get(s.cursor).map(|r| r.id) else { return };
    s.open = false;
    forget_preview(h, cx);
    h.open_hit(id, window, cx);
    cx.notify();
}

/// A press in the preview: the note it shows opened as Return opens one,
/// with the caret where it was pressed.
fn open_previewed<H: SearchHost>(h: &mut H, at: Option<Pos>, window: &mut Window, cx: &mut Context<H>) {
    let s = h.search_mut();
    let Some(id) = s.shown else { return };
    s.open = false;
    forget_preview(h, cx);
    h.open_hit_at(id, at, window, cx);
    cx.notify();
}

/// The selection moved (a key, the pointer).
fn follow_move<H: SearchHost>(h: &mut H, cx: &mut Context<H>) {
    follow_change(h, cx);
}

/// A change (a move, a key typed): the preview follows it at most once
/// per `PREVIEW_WAIT`. The first after a rest shows at once; in a burst,
/// the next turn shows whatever is selected then, so the preview keeps
/// up while a key is held, and the last change always shows.
fn follow_change<H: SearchHost>(h: &mut H, cx: &mut Context<H>) {
    let at = cx.background_executor().now();
    let s = h.search_mut();
    if s.wait.is_some() {
        return;
    }
    let since = s.shown_at.map(|t| at.saturating_duration_since(t));
    match since {
        Some(d) if d < PREVIEW_WAIT => {
            let left = PREVIEW_WAIT - d;
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(left).await;
                let _ = this.update(cx, |h, cx| {
                    let now = cx.background_executor().now();
                    h.search_mut().shown_at = Some(now);
                    show_selected(h, cx);
                });
            });
            h.search_mut().wait = Some(wait);
        }
        _ => {
            s.shown_at = Some(at);
            show_selected(h, cx);
        }
    }
}

/// The selected note in the preview, as the library has it, its matches
/// marked. The same note again: only the marks change.
fn show_selected<H: SearchHost>(h: &mut H, cx: &mut Context<H>) {
    let (id, blocks) = {
        let (lib, s) = h.search_parts(cx);
        let id = s.results.get(s.cursor).map(|r| r.id);
        (id, id.and_then(|id| lib.get(id)).map(|d| d.blocks.clone()).unwrap_or_default())
    };
    let s = h.search_mut();
    s.wait = None;
    if !s.open || (s.shown == id && s.shown_words == s.words) {
        return;
    }
    let same = s.shown == id;
    s.shown = id;
    s.shown_words = s.words.clone();
    let words = s.words.clone();
    s.preview.update(cx, |ed, cx| {
        if !same {
            #[cfg(test)]
            PREVIEW_SET.set(PREVIEW_SET.get() + 1);
            ed.set_blocks(blocks, cx);
        }
        ed.mark_words(&words);
        cx.notify();
    });
    cx.notify();
}

/// The search closed: the preview empty, its pictures not kept for it.
fn forget_preview<H: SearchHost>(h: &mut H, cx: &mut Context<H>) {
    let s = h.search_mut();
    s.wait = None;
    s.shown = None;
    s.shown_words.clear();
    s.preview.update(cx, |ed, cx| {
        ed.set_blocks(Vec::new(), cx);
        ed.mark_words(&[]);
        ed.let_go_of_pictures(cx);
    });
}

/// Another row, kept in view.
fn step<H: SearchHost>(h: &mut H, to: Step, cx: &mut Context<H>) {
    let s = h.search_mut();
    let Some(i) = to.from(Some(s.cursor), s.results.len(), &s.scroll) else { return };
    s.cursor = i;
    s.scroll.scroll_to_item(s.cursor);
    follow_move(h, cx);
    cx.notify();
}

/// The matched words of `text` in the foreground colour and semibold, for
/// a [`StyledText`] whose other text is muted.
pub fn highlights(text: &str, words: &[String]) -> Vec<(Range<usize>, HighlightStyle)> {
    let mark = HighlightStyle { color: Some(color::foreground()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    match_ranges(text, words).into_iter().map(|r| (r, mark)).collect()
}

fn marked(text: &str, words: &[String]) -> StyledText {
    StyledText::new(text.to_string()).with_highlights(highlights(text, words))
}

/// The overlay, over the whole window. A click outside the card closes it.
pub fn render<H: SearchHost>(h: &H, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let s = h.search();
    let does = Does { step: step::<H>, take: open_selected::<H>, close: close_search::<H> };
    let card = s.keys.card(dialog::card("search-card", window.viewport_size()), h.vim(cx), does, window, cx);
    let lib = h.library(cx);
    let cursor = s.cursor.min(s.results.len().saturating_sub(1));
    let view = window.viewport_size();
    let preview = !dialog::is_narrow(view);
    // The preview's editor has no height of its own: the card is as tall
    // as it may be, as it was with a note's text in it.
    let card = card.when(preview, |c| c.h(px(dialog::card_size(view).1)));

    dialog::backdrop()
        .on_mouse_down(MouseButton::Left, cx.listener(|h, _, window, cx| close_search(h, window, cx)))
        .child(
            card.child(search_input(s, window))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(results_pane(s, cursor, preview, cx))
                        .when(preview, |d| {
                            let title = preview_title(s, lib);
                            d.child(div().w(px(1.)).bg(color::border())).child(preview_pane(title, &s.preview))
                        }),
                ),
        )
        .into_any_element()
}

fn search_input(s: &Search, window: &Window) -> AnyElement {
    let count = s.results.len();
    let counter = if s.words.is_empty() {
        String::new()
    } else if count == 0 {
        "no matches".into()
    } else {
        format!("{count} results")
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .py(px(12.))
        .border_b_1()
        .border_color(color::border())
        .child(icon("search", 16., color::muted_foreground()))
        .child(div().flex_1().min_w_0().flex().child(s.field.clone()))
        .children(s.keys.hint(window))
        .child(div().flex_none().text_size(px(crate::design::shape::ui_caption())).text_color(color::muted_foreground()).child(counter))
        .into_any_element()
}

fn results_pane<H: SearchHost>(s: &Search, cursor: usize, preview: bool, cx: &Context<H>) -> AnyElement {
    let recent = s.words.is_empty() && !s.results.is_empty();
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .map(|d| if preview { d.w(px(RESULTS_W)).flex_none() } else { d.flex_1().min_w_0() })
        .when(recent, |d| {
            d.child(
                div()
                    .px(px(16.))
                    .pt(px(10.))
                    .text_size(px(crate::design::shape::ui_caption()))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color::muted_foreground())
                    .child("Recent"),
            )
        })
        .child(
            div()
                // Height from the row (stretch), not `h_full`: a percentage
                // of a flexed row's height resolves to the content's height
                // in some taffy versions, and the list then never scrolls.
                .id("search-results-scroll")
                .debug_selector(|| "search-results".into())
                .track_scroll(&s.scroll)
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .pt(px(8.))
                .overflow_y_scroll()
                .map(|d| s.keys.list(d))
                .children(s.results.iter().enumerate().map(|(i, hit)| result_row(i == cursor, i, hit, &s.words, cx))),
        )
        .child(crate::design::scroll::bar("search-bar", s.scroll.clone()))
        .into_any_element()
}

fn result_row<H: SearchHost>(selected: bool, index: usize, hit: &SearchHit, words: &[String], cx: &Context<H>) -> AnyElement {
    let searching = !words.is_empty();
    div()
        .id(("hit", index))
        .when(selected, |d| d.debug_selector(|| "search-hit-selected".into()))
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(2.))
        .mx(px(6.))
        .mb(px(2.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(crate::design::shape::radius()))
        .when(selected, |d| d.bg(color::sidebar_selected()))
        .cursor_control()
        .child(
            div()
                .text_size(px(crate::design::shape::ui_text()))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(if searching { color::muted_foreground() } else { color::foreground() })
                .child(marked(&hit.title, words)),
        )
        .when(!hit.path.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(crate::design::shape::ui_caption()))
                    .text_color(color::muted_foreground())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(hit.path.clone()),
            )
        })
        .when(!hit.snippet.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(crate::design::shape::ui_small()))
                    .text_color(color::muted_foreground())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(marked(&hit.snippet, words)),
            )
        })
        // Only a real move selects: not the list scrolling under a resting
        // pointer, which the keys do.
        .on_mouse_move(cx.listener(move |h, ev: &MouseMoveEvent, _, cx| {
            let s = h.search_mut();
            if s.pointer == Some(ev.position) {
                return;
            }
            s.pointer = Some(ev.position);
            if s.cursor != index {
                s.cursor = index;
                follow_move(h, cx);
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |h, _, window, cx| {
                h.search_mut().cursor = index;
                open_selected(h, window, cx);
            }),
        )
        .into_any_element()
}

/// The title above the preview: the note it shows (while a move waits,
/// not yet the selected one).
pub(crate) fn preview_title(s: &Search, lib: &Library) -> Option<String> {
    s.shown.map(|id| title_of(lib, id))
}

/// The note shown, as the editor draws it, its title above.
fn preview_pane(title: Option<String>, editor: &Entity<Editor>) -> AnyElement {
    div()
        .debug_selector(|| "search-preview".into())
        // No menu in it: the editor is read-only, so a right-click would
        // open an AI reply's menu ("Insert into Note"), which took the
        // keys from the search. Stopped before the editor sees the press.
        .capture_any_mouse_down(|ev, _, cx| {
            if ev.button == MouseButton::Right {
                cx.stop_propagation();
            }
        })
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .text_color(color::foreground())
        .when_some(title, |d, t| {
            d.child(
                div()
                    .px(px(20.))
                    .pt(px(20.))
                    .pb(px(4.))
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .child(t),
            )
        })
        .child(div().flex_1().min_h_0().flex().flex_col().child(editor.clone()))
        .into_any_element()
}

/// `LSA_BENCH_DB=<copy of library.db> cargo test --profile quick
/// search_keystroke_timing -- --ignored --nocapture`
#[cfg(test)]
#[::core::prelude::v1::test]
#[ignore]
fn search_keystroke_timing() {
    let Ok(path) = std::env::var("LSA_BENCH_DB") else { return };
    let lib = crate::persistence::load_at(std::path::Path::new(&path)).expect("load");
    let mut ix = SearchIndex::default();
    let t = std::time::Instant::now();
    run_search(&lib, &mut ix, "s", 60);
    println!("first search (builds the index): {:?} for {} notes", t.elapsed(), lib.len());
    for q in ["c", "ca", "cal", "call", "calligra", "calligraphies", "the", "e"] {
        let t = std::time::Instant::now();
        let n = 20;
        let mut hits = Vec::new();
        for _ in 0..n {
            hits = run_search(&lib, &mut ix, q, 60);
        }
        println!("{q:>14}: {:?} per keystroke, first: {:?}", t.elapsed() / n, hits.first().map(|h| &h.title));
    }
}

#[cfg(test)]
#[path = "search_overlay_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "search_preview_tests.rs"]
mod preview_tests;
