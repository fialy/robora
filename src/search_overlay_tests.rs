//! The ⌘K search overlay, drawn in a test window around a small host
//! (the Workspace opens the real library, so it isn't used here).

use super::{Recent, Search, SearchHost, highlights, open_search, render, watch};
use gpui::{
    ClipboardItem, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use learning_skills_core::{Block, BlockId, BlockKind, DocId, Library, RichText};

struct Host {
    lib: Library,
    search: Search,
    opened: Vec<DocId>,
}

impl SearchHost for Host {
    fn search(&self) -> &Search {
        &self.search
    }
    fn library<'a>(&'a self, _: &'a gpui::App) -> &'a Library {
        &self.lib
    }
    fn search_parts<'a>(&'a mut self, _: &'a gpui::App) -> (&'a Library, &'a mut Search) {
        (&self.lib, &mut self.search)
    }
    fn search_mut(&mut self) -> &mut Search {
        &mut self.search
    }
    fn open_hit(&mut self, id: DocId, _: &mut Window, _: &mut Context<Self>) {
        self.opened.push(id);
        self.search.recent.push(id);
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.search.open.then(|| render(self, window, cx));
        div().size_full().children(overlay)
    }
}

impl Host {
    fn new(lib: Library, query: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = Search::new(query, cx);
        watch(&search, window, cx).detach();
        Self { lib, search, opened: Vec::new() }
    }
}

fn note(lib: &mut Library, title: &str, body: &str) -> DocId {
    let id = lib.add_for_tests(title, None);
    let mut b = Block::new(BlockId(1), BlockKind::Text);
    b.text = RichText::plain(body);
    lib.get_mut(id).unwrap().blocks = vec![b];
    id
}

/// The overlay open, empty, in a `w` × `h` window.
fn show(cx: &mut TestAppContext, lib: Library, w: f32, h: f32) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::design::text_field::init(cx);
        crate::list_keys::init(cx);
    });
    let (host, cx) = cx.add_window_view(|window, cx| Host::new(lib, "", window, cx));
    cx.simulate_resize(size(px(w), px(h)));
    host.update_in(cx, open_search);
    cx.run_until_parked();
    (host, cx)
}

fn query(host: &Entity<Host>, cx: &mut VisualTestContext) -> String {
    host.read_with(cx, |h, cx| h.search.field.read(cx).text().to_string())
}

fn titles(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<String> {
    host.read_with(cx, |h, _| h.search.results.iter().map(|r| r.title.clone()).collect())
}

fn cursor(host: &Entity<Host>, cx: &mut VisualTestContext) -> usize {
    host.read_with(cx, |h, _| h.search.cursor)
}

#[gpui::test]
fn paste_puts_the_text_in_the_query_and_searches(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    note(&mut lib, "Zettelkasten", "");
    note(&mut lib, "Other", "");
    let (host, cx) = show(cx, lib, 1200., 900.);
    cx.write_to_clipboard(ClipboardItem::new_string("zettel".into()));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    assert_eq!(query(&host, cx), "zettel");
    assert_eq!(titles(&host, cx), ["Zettelkasten"]);
}

#[gpui::test]
fn the_last_search_is_selected_so_typing_replaces_it(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    note(&mut lib, "Rust", "");
    note(&mut lib, "Sync", "");
    cx.update(|cx| {
        crate::design::text_field::init(cx);
        crate::list_keys::init(cx);
    });
    let (host, cx) = cx.add_window_view(|window, cx| Host::new(lib, "rust", window, cx));
    host.update_in(cx, open_search);
    cx.run_until_parked();
    assert_eq!(titles(&host, cx), ["Rust"]);
    cx.simulate_keystrokes("s y");
    cx.run_until_parked();
    assert_eq!(query(&host, cx), "sy");
    assert_eq!(titles(&host, cx), ["Sync"]);
}

#[gpui::test]
fn the_selected_row_stays_in_view_while_moving_down(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    for i in 0..30 {
        note(&mut lib, &format!("Note {i:02}"), "a body line long enough to make a snippet");
    }
    let (host, cx) = show(cx, lib, 1200., 900.);
    cx.simulate_keystrokes("n o t e");
    cx.run_until_parked();
    assert_eq!(titles(&host, cx).len(), 30);
    for _ in 0..25 {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
    assert_eq!(cursor(&host, cx), 25);
    let list = cx.debug_bounds("search-results").expect("the results list is drawn");
    let row = cx.debug_bounds("search-hit-selected").expect("the selected row is drawn");
    assert!(
        row.top() >= list.top() && row.bottom() <= list.bottom(),
        "row {row:?} outside the list {list:?}"
    );
}

#[gpui::test]
fn a_resting_pointer_doesnt_take_the_selection(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    for i in 0..30 {
        note(&mut lib, &format!("Note {i:02}"), "");
    }
    let (host, cx) = show(cx, lib, 1200., 900.);
    cx.simulate_keystrokes("n o t e");
    cx.run_until_parked();
    // The pointer moves onto the list: the row under it is selected.
    let list = cx.debug_bounds("search-results").expect("the results list is drawn");
    let at = point(list.left() + px(40.), list.top() + px(80.));
    cx.simulate_mouse_move(at, None, Default::default());
    cx.run_until_parked();
    let under = cursor(&host, cx);
    assert!(under > 0, "moving onto a row selects it");
    // Keys move the selection; the list scrolls under the resting pointer,
    // and a move event at the same place (as after a scroll) changes nothing.
    for _ in 0..20 {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
    cx.simulate_mouse_move(at, None, Default::default());
    cx.run_until_parked();
    assert_eq!(cursor(&host, cx), under + 20);
}

#[gpui::test]
fn on_a_narrow_window_the_card_fits_and_the_preview_is_hidden(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    note(&mut lib, "Zettelkasten", "a body");
    let (_host, cx) = show(cx, lib, 600., 700.);
    cx.simulate_keystrokes("z e t");
    cx.run_until_parked();
    let card = cx.debug_bounds("search-card").expect("the card is drawn");
    // 24pt free on each side, and below.
    assert!(card.left() >= px(24.) && card.right() <= px(576.), "card {card:?} not inside a 600pt window's margins");
    assert!(card.bottom() <= px(700. - 24.), "card {card:?} too tall for the window");
    assert!(cx.debug_bounds("search-preview").is_none(), "no preview below 640pt");
}

#[gpui::test]
fn on_a_wide_window_the_preview_shows(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    note(&mut lib, "Zettelkasten", "a body");
    let (_host, cx) = show(cx, lib, 1200., 900.);
    cx.simulate_keystrokes("z e t");
    cx.run_until_parked();
    let card = cx.debug_bounds("search-card").expect("the card is drawn");
    assert_eq!(card.size.width, px(880.));
    assert!(cx.debug_bounds("search-preview").is_some());
}

#[gpui::test]
fn an_empty_query_lists_the_notes_opened_newest_first(cx: &mut TestAppContext) {
    let mut lib = Library::new();
    let a = note(&mut lib, "A", "");
    let b = note(&mut lib, "B", "");
    let c = note(&mut lib, "C", "");
    note(&mut lib, "Never opened", "");
    let (host, cx) = show(cx, lib, 1200., 900.);
    for id in [a, b, c] {
        host.update_in(cx, |h, window, cx| h.open_hit(id, window, cx));
    }
    host.update_in(cx, open_search);
    cx.run_until_parked();
    assert_eq!(query(&host, cx), "");
    assert_eq!(titles(&host, cx), ["C", "B", "A"]);
    // Enter opens the newest.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    host.read_with(cx, |h, _| assert_eq!(h.opened.last(), Some(&c)));
}

#[::core::prelude::v1::test]
fn recent_keeps_twenty_newest_first_without_repeats() {
    let mut r = Recent::default();
    for i in 1..=25 {
        r.push(DocId(i));
    }
    r.push(DocId(10));
    let ids = r.ids();
    assert_eq!(ids.len(), 20);
    assert_eq!(ids[0], DocId(10));
    assert_eq!(ids[1], DocId(25));
    assert_eq!(ids.iter().filter(|&&d| d == DocId(10)).count(), 1);
    // Saved in meta and read back the same.
    assert_eq!(Recent::from_meta(&r.to_meta()).ids(), ids);
    assert!(Recent::from_meta("junk,,3").ids() == [DocId(3)]);
}

#[::core::prelude::v1::test]
fn the_query_words_are_marked_semibold() {
    let words = learning_skills_core::search::query_words("rust sync");
    let marks = highlights("Sync in Rust", &words);
    let ranges: Vec<_> = marks.iter().map(|(r, _)| r.clone()).collect();
    assert_eq!(ranges, [0..4, 8..12]);
    assert!(marks.iter().all(|(_, s)| s.font_weight == Some(FontWeight::SEMIBOLD)));
}
