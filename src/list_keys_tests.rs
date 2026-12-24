//! The keys of ⌘K's search and "Move to…", in a whole `Workspace` on a
//! temporary library. Nearly every test runs in both cards.

use crate::app::Workspace;
use crate::sidebar::Slot;
use gpui::{ClipboardItem, Entity, EntityInputHandler, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::DocId;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Card {
    Search,
    Move,
}
use Card::{Move, Search};

/// Forty notes "Oak 00"…, and one, "SYNC TEST mover", to move.
fn open(cx: &mut TestAppContext, vim: bool) -> (Entity<Workspace>, DocId, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1200.), px(800.)));
    let mover = ws.update(cx, |ws, cx| {
        ws.editor.update(cx, |ed, cx| ed.set_vim(vim, false, cx));
        ws.shared.update(cx, |sh, cx| {
            cx.notify();
            for i in 0..40 {
                sh.library.create_note(&format!("Oak {i:02}"), None).unwrap();
            }
            sh.library.create_note("SYNC TEST mover", None).unwrap()
        })
    });
    cx.run_until_parked();
    (ws, mover, cx)
}

fn show(card: Card, ws: &Entity<Workspace>, mover: DocId, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| match card {
        Search => crate::search_overlay::open_search(ws, window, cx),
        Move => ws.open_move(mover, Slot::Tree, window, cx),
    });
    cx.run_until_parked();
}

/// The query, the rows, and which is picked. `None`: closed.
fn state(card: Card, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(String, Vec<Option<DocId>>, Option<usize>)> {
    ws.read_with(cx, |ws, cx| match card {
        Search => ws.search.open.then(|| {
            let rows: Vec<_> = ws.search.results.iter().map(|r| Some(r.id)).collect();
            let at = (!rows.is_empty()).then_some(ws.search.cursor);
            (ws.search.query(cx), rows, at)
        }),
        Move => crate::move_picker::listed(ws, cx).map(|(rows, at, q)| (q, rows, at)),
    })
}

/// The field's text as shown (with a `j` that's held back).
fn field_text(card: Card, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| match card {
        Search => ws.search.field.read(cx).text().to_string(),
        Move => crate::move_picker::field_of(ws).read(cx).text().to_string(),
    })
}

fn query(card: Card, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    state(card, ws, cx).expect("open").0
}

fn picked(card: Card, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    state(card, ws, cx).expect("open").2.expect("a row is picked")
}

fn keys(k: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(k);
    cx.run_until_parked();
}

fn in_list(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("list-keys-hint").is_some()
}

/// The picked row is drawn inside its list.
#[track_caller]
fn in_view(card: Card, cx: &mut VisualTestContext) {
    let (list, row) = match card {
        Search => ("search-results", "search-hit-selected"),
        Move => ("move-list", "move-row-picked"),
    };
    let (list, row) = (cx.debug_bounds(list).unwrap(), cx.debug_bounds(row).expect("drawn"));
    assert!(row.top() >= list.top() - px(1.) && row.bottom() <= list.bottom() + px(1.), "{card:?}: {row:?} in {list:?}");
}

/// Where the note is now, or which note opened.
fn took(card: Card, ws: &Entity<Workspace>, mover: DocId, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, cx| match card {
        Search => ws.current,
        Move => ws.lib(cx).parent(mover),
    })
}

fn both(cx: &mut TestAppContext, name: &'static str, vim: bool, f: impl Fn(Card, &Entity<Workspace>, DocId, &mut VisualTestContext)) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new(name);
    let (ws, mover, cx) = open(cx, vim);
    for card in [Search, Move] {
        show(card, &ws, mover, cx);
        f(card, &ws, mover, cx);
        if state(card, &ws, cx).is_some() {
            keys("escape", cx);
        }
        assert!(state(card, &ws, cx).is_none(), "{card:?} closed");
    }
}

#[gpui::test]
fn jk_goes_to_the_list_and_return_takes_the_row(cx: &mut TestAppContext) {
    both(cx, "keys-jk", true, |card, ws, mover, cx| {
        keys("o a k", cx);
        assert!(!in_list(cx));
        keys("j k", cx);
        assert!(in_list(cx), "{card:?}");
        let (q, rows, at) = state(card, ws, cx).unwrap();
        assert_eq!((q.as_str(), at), ("oak", Some(0)), "{card:?}: without the j");
        keys("j j k", cx);
        assert_eq!((query(card, ws, cx).as_str(), picked(card, ws, cx)), ("oak", 1), "{card:?}");
        keys("enter", cx);
        assert!(state(card, ws, cx).is_none());
        assert_eq!(took(card, ws, mover, cx), rows[1], "{card:?}");
    });
}

#[gpui::test]
fn letters_in_the_list_are_never_typed(cx: &mut TestAppContext) {
    both(cx, "keys-letters", true, |card, ws, _, cx| {
        for back in ["i", "a", "/"] {
            keys("cmd-a backspace o a k left j k", cx);
            keys("x z space 1 shift-x l", cx);
            assert_eq!((query(card, ws, cx).as_str(), picked(card, ws, cx), in_list(cx)), ("oak", 0, true), "{card:?}");
            keys(back, cx);
            assert!(!in_list(cx));
            keys("space 0", cx);
            assert_eq!(query(card, ws, cx), "oak 0", "{card:?}: {back} types on at the end");
        }
    });
}

#[gpui::test]
fn escape_closes_from_both(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-escape");
    let (ws, mover, cx) = open(cx, true);
    for card in [Search, Move] {
        for first in ["o", "o j k"] {
            show(card, &ws, mover, cx);
            assert!(!in_list(cx), "{card:?}: it opens in typing every time");
            keys(first, cx);
            keys("escape", cx);
            assert!(state(card, &ws, cx).is_none(), "{card:?} after {first}");
            assert!(ws.update_in(cx, |ws, window, cx| ws.editor.read(cx).focus_handle(cx).is_focused(window)), "the note has the keys again");
        }
    }
}

/// q in the list (the field's Normal mode, after jk) closes the card as
/// Escape does; while typing it's a q (his ask on build 884).
#[gpui::test]
fn q_closes_from_the_list_and_is_typed_while_typing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-q");
    let (ws, mover, cx) = open(cx, true);
    for card in [Search, Move] {
        show(card, &ws, mover, cx);
        keys("o q", cx);
        assert_eq!(query(card, &ws, cx), "oq", "{card:?}: typing, q is a q");
        keys("j k", cx);
        assert!(in_list(cx));
        keys("q", cx);
        assert!(state(card, &ws, cx).is_none(), "{card:?}: q closed it");
        assert!(ws.update_in(cx, |ws, window, cx| ws.editor.read(cx).focus_handle(cx).is_focused(window)), "the note has the keys again");
    }
}

/// With Vim keys off only Ctrl-N and Ctrl-P are new.
#[gpui::test]
fn without_vim_jk_is_text(cx: &mut TestAppContext) {
    both(cx, "keys-novim", false, |card, ws, _, cx| {
        keys("j k", cx);
        assert_eq!((query(card, ws, cx).as_str(), in_list(cx)), ("jk", false), "{card:?}");
        keys("cmd-a backspace o a k ctrl-n ctrl-n ctrl-n ctrl-p", cx);
        assert_eq!((query(card, ws, cx).as_str(), picked(card, ws, cx)), ("oak", 2), "{card:?}");
        keys("down up up", cx);
        assert_eq!(picked(card, ws, cx), 1, "{card:?}: the arrows as before");
    });
}

#[gpui::test]
fn first_last_and_half_a_page(cx: &mut TestAppContext) {
    both(cx, "keys-pages", true, |card, ws, _, cx| {
        keys("o a k j k", cx);
        let last = state(card, ws, cx).unwrap().1.len() - 1;
        assert_eq!(last, 39);
        keys("shift-g", cx);
        assert_eq!(picked(card, ws, cx), last);
        in_view(card, cx);
        keys("j", cx);
        assert_eq!(picked(card, ws, cx), last, "no further");
        keys("g g", cx);
        assert_eq!(picked(card, ws, cx), 0);
        in_view(card, cx);
        // A `g` alone does nothing, and doesn't swallow the next key.
        keys("g j k", cx);
        assert_eq!(picked(card, ws, cx), 0);
        keys("g j", cx);
        assert_eq!(picked(card, ws, cx), 1, "{card:?}");
        keys("k ctrl-d", cx);
        let half = picked(card, ws, cx);
        let (list, row) = match card { Search => ("search-results", "search-hit-selected"), Move => ("move-list", "move-row-picked") };
        let rows = cx.debug_bounds(list).unwrap().size.height / cx.debug_bounds(row).unwrap().size.height;
        assert!((half as f32 - rows / 2.).abs() <= 1.5, "{card:?}: {half} of {rows} rows");
        in_view(card, cx);
        keys("ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d ctrl-d", cx);
        assert_eq!(picked(card, ws, cx), last);
        in_view(card, cx);
        keys("ctrl-u", cx);
        assert_eq!(picked(card, ws, cx), last - half, "{card:?}: as far back");
        keys("ctrl-n ctrl-p ctrl-p down up", cx);
        assert_eq!(picked(card, ws, cx), last - half - 1);
        in_view(card, cx);
    });
}

#[gpui::test]
fn an_empty_list_breaks_nothing(cx: &mut TestAppContext) {
    both(cx, "keys-empty", true, |card, ws, _, cx| {
        keys("z z z j k", cx);
        assert_eq!(state(card, ws, cx), Some(("zzz".into(), vec![], None)), "{card:?}");
        keys("j k g g shift-g ctrl-d ctrl-u ctrl-n enter", cx);
        assert!(in_list(cx) && state(card, ws, cx).is_some(), "{card:?}: still open");
        keys("i backspace", cx);
        assert_eq!(query(card, ws, cx), "zz");
    });
}

/// `jk` counts only within 300 ms, as in the note.
#[gpui::test]
fn jk_counts_only_within_300_ms(cx: &mut TestAppContext) {
    both(cx, "keys-jk-time", true, |card, ws, _, cx| {
        keys("o j", cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(500));
        keys("k", cx);
        assert_eq!((query(card, ws, cx).as_str(), in_list(cx)), ("ojk", false), "{card:?}: slowly, text");
        keys("j", cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        keys("k", cx);
        assert_eq!((query(card, ws, cx).as_str(), in_list(cx)), ("ojk", true), "{card:?}: quickly, to the list");
    });
}

/// The results as they are: the search's, set how many times, or the
/// move card's rows.
fn results(card: Card, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Vec<Option<DocId>>, usize) {
    let rows = state(card, ws, cx).expect("open").1;
    (rows, if card == Search { crate::search_overlay::REFRESHED.get() } else { 0 })
}

fn wait(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(std::time::Duration::from_millis(ms));
    cx.run_until_parked();
}

/// `jk` doesn't make the results flash (new-child-and-search-jk.md): the
/// `j` shows at once, but the results stay as they were for its second.
#[gpui::test]
fn jk_never_replaces_the_results(cx: &mut TestAppContext) {
    both(cx, "keys-jk-flash", true, |card, ws, _, cx| {
        keys("o a k 0", cx);
        let before = results(card, ws, cx);
        keys("j", cx);
        assert_eq!(field_text(card, ws, cx), "oak0j", "{card:?}: the j shows");
        assert_eq!(results(card, ws, cx), before, "{card:?}: not on the j");
        wait(200, cx);
        keys("k", cx);
        assert_eq!(results(card, ws, cx), before, "{card:?}: never replaced");
        assert!(in_list(cx), "{card:?}");
    });
}

/// Another letter after the `j`: its results at once.
#[gpui::test]
fn a_j_inside_a_word_searches_at_once(cx: &mut TestAppContext) {
    both(cx, "keys-jk-word", true, |card, ws, _, cx| {
        keys("o a k j", cx);
        wait(100, cx);
        let set = results(card, ws, cx).1;
        keys("a", cx);
        assert_eq!(query(card, ws, cx), "oakja", "{card:?}");
        assert!(results(card, ws, cx).0.is_empty(), "{card:?}: the results for oakja, none");
        if card == Search {
            assert_eq!(results(card, ws, cx).1, set + 1, "set once, on the a");
        }
    });
}

/// A `j` and then nothing: its results once the `jk` time (300 ms) is
/// over.
#[gpui::test]
fn a_last_j_searches_after_the_jk_time(cx: &mut TestAppContext) {
    both(cx, "keys-jk-pause", true, |card, ws, _, cx| {
        keys("o a k", cx);
        let before = results(card, ws, cx);
        keys("j", cx);
        wait(250, cx);
        assert_eq!((query(card, ws, cx).as_str(), results(card, ws, cx)), ("oak", before.clone()), "{card:?}: not yet");
        wait(100, cx);
        assert_eq!(query(card, ws, cx), "oakj", "{card:?}: now");
        assert_ne!(results(card, ws, cx).0, before.0, "{card:?}: its results");
    });
}

/// A `j`, then a key that isn't a letter: the `j` is text, its results
/// at once.
#[gpui::test]
fn a_j_then_an_arrow_searches_at_once(cx: &mut TestAppContext) {
    both(cx, "keys-jk-arrow", true, |card, ws, _, cx| {
        for between in ["left", "ctrl-n"] {
            keys("cmd-a backspace o a k", cx);
            let before = results(card, ws, cx);
            keys("j", cx);
            keys(between, cx);
            assert_eq!(query(card, ws, cx), "oakj", "{card:?}: {between}");
            assert_ne!(results(card, ws, cx).0, before.0, "{card:?}: {between}");
            if in_list(cx) {
                keys("i", cx);
            }
        }
    });
}

/// `jjk`: the first `j` is text, and its results come.
#[gpui::test]
fn jj_then_k_searches_with_one_j(cx: &mut TestAppContext) {
    both(cx, "keys-jjk", true, |card, ws, _, cx| {
        keys("o a k", cx);
        let before = results(card, ws, cx);
        keys("j j k", cx);
        assert!(in_list(cx), "{card:?}");
        assert_eq!(query(card, ws, cx), "oakj", "{card:?}");
        assert_ne!(results(card, ws, cx).0, before.0, "{card:?}: the results for oakj");
    });
}

/// With Vim keys off a `j` searches at once.
#[gpui::test]
fn without_vim_a_j_searches_at_once(cx: &mut TestAppContext) {
    both(cx, "keys-jk-novim", false, |card, ws, _, cx| {
        keys("o a k", cx);
        let before = results(card, ws, cx);
        keys("j", cx);
        assert_eq!(query(card, ws, cx), "oakj", "{card:?}");
        assert_ne!(results(card, ws, cx).0, before.0, "{card:?}");
    });
}

/// Only a `k` typed right after a typed `j`.
#[gpui::test]
fn a_j_then_something_else_then_k_is_text(cx: &mut TestAppContext) {
    both(cx, "keys-broken", true, |card, ws, _, cx| {
        let text = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
            assert!(!in_list(cx), "{card:?}");
            let q = query(card, ws, cx);
            keys("cmd-a backspace", cx);
            q
        };
        for between in ["down", "right", "ctrl-n", "end"] {
            keys("j", cx);
            keys(between, cx);
            keys("k", cx);
            assert_eq!(text(ws, cx), "jk", "{card:?}: {between}");
        }
        keys("j", cx);
        let field = ws.read_with(cx, |ws, _| match card {
            Search => ws.search.field.clone(),
            Move => crate::move_picker::field_of(ws),
        });
        let id = field.entity_id();
        let at = cx.debug_bounds(Box::leak(format!("text-field-{id}").into_boxed_str())).unwrap();
        cx.simulate_click(gpui::point(at.right() - px(2.), at.center().y), Modifiers::none());
        keys("k", cx);
        assert_eq!(text(ws, cx), "jk", "{card:?}: a click");
        cx.write_to_clipboard(ClipboardItem::new_string("j".into()));
        keys("cmd-v k", cx);
        assert_eq!(text(ws, cx), "jk", "{card:?}: pasted");
        // An input method's j, still being composed, and then its text.
        field.update_in(cx, |f, window, cx| {
            f.replace_and_mark_text_in_range(None, "j", None, window, cx);
            f.replace_text_in_range(None, "j", window, cx);
            f.replace_text_in_range(None, "k", window, cx);
        });
        cx.run_until_parked();
        assert_eq!(text(ws, cx), "jk", "{card:?}: composed");
        keys("j j k", cx);
        assert!(in_list(cx));
        assert_eq!(query(card, ws, cx), "j", "{card:?}: the last j only");
    });
}

/// The query just after it opens is selected, so the `j` replaces it: it's
/// put back whole, with its results.
#[gpui::test]
fn jk_at_once_keeps_the_last_query(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-last");
    let (ws, mover, cx) = open(cx, true);
    show(Search, &ws, mover, cx);
    keys("o a k space 3 escape", cx);
    show(Search, &ws, mover, cx);
    let before = state(Search, &ws, cx);
    assert_eq!(before.as_ref().map(|b| (b.0.as_str(), b.1.len() < 40 && !b.1.is_empty())), Some(("oak 3", true)));
    keys("j k", cx);
    assert!(in_list(cx));
    assert_eq!(state(Search, &ws, cx), before);
}

/// A click on the query goes back to typing; one on a row leaves the keys
/// where they are. ⌘ shortcuts work in the list.
#[gpui::test]
fn clicks_and_shortcuts(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-clicks");
    let (ws, mover, cx) = open(cx, true);
    show(Move, &ws, mover, cx);
    keys("o a k down", cx);
    let row = cx.debug_bounds("move-row-picked").unwrap().center();
    cx.simulate_click(row, Modifiers::none());
    keys("space", cx);
    assert_eq!(query(Move, &ws, cx), "oak ", "still typing");
    keys("j k", cx);
    cx.simulate_click(row, Modifiers::none());
    assert!(in_list(cx), "still in the list");
    let field = ws.read_with(cx, |ws, _| crate::move_picker::field_of(ws).entity_id());
    let at = cx.debug_bounds(Box::leak(format!("text-field-{field}").into_boxed_str())).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(!in_list(cx), "typing again");
    keys("escape", cx);
    show(Search, &ws, mover, cx);
    keys("o j k", cx);
    let open = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.sidebar_open);
    let before = open(&ws, cx);
    crate::test_keys::press_command(cx, "panel.sidebar");
    assert_eq!(open(&ws, cx), !before);
}

/// Vim keys turned off while it's open: typing again.
#[gpui::test]
fn vim_turned_off_goes_back_to_typing(cx: &mut TestAppContext) {
    both(cx, "keys-off", true, |card, ws, _, cx| {
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(true, false, cx)));
        keys("o a k j k", cx);
        assert!(in_list(cx));
        ws.update(cx, |ws, cx| ws.editor.update(cx, |ed, cx| ed.set_vim(false, false, cx)));
        cx.run_until_parked();
        assert!(!in_list(cx), "{card:?}");
        keys("j k", cx);
        assert_eq!(query(card, ws, cx), "oakjk", "{card:?}");
    });
}

/// "Move to…": the top level, and the row after a folded note, whose own
/// notes aren't rows; a note inside it is reached by its title.
#[gpui::test]
fn move_to_reaches_the_top_level_and_past_a_fold(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-fold");
    let (ws, mover, cx) = open(cx, true);
    let (folded, inside, next) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let oak = |n: &str, sh: &crate::shared::Shared| *sh.library.roots().iter().find(|r| sh.library.get(**r).unwrap().title.text == n).unwrap();
            let (folded, next) = (oak("Oak 00", sh), oak("Oak 01", sh));
            (folded, sh.library.create_note("Acorn", Some(folded)).unwrap(), next)
        })
    });
    let row_of = |id: DocId, cx: &mut VisualTestContext| state(Move, &ws, cx).unwrap().1.iter().position(|r| *r == Some(id));
    show(Move, &ws, mover, cx);
    let (at, after) = (row_of(folded, cx).unwrap(), row_of(next, cx).unwrap());
    assert_eq!((after, row_of(inside, cx)), (at + 1, None), "folded");
    keys("j k g g", cx);
    for _ in 0..after {
        keys("j", cx);
    }
    assert_eq!(picked(Move, &ws, cx), after);
    keys("enter", cx);
    assert_eq!(took(Move, &ws, mover, cx), Some(next));
    show(Move, &ws, mover, cx);
    keys("a c o r n j k enter", cx);
    assert_eq!(took(Move, &ws, mover, cx), Some(inside));
    show(Move, &ws, mover, cx);
    keys("j k g g enter", cx);
    assert_eq!(took(Move, &ws, mover, cx), None, "the top level");
}

/// Forgotten (a secret field's Remove Key, or any `forget`) right after a
/// `j`: the held `j` goes with it, and its timer never says the emptied
/// field changed. (`forget` is the owner's build's, for its key.)
#[cfg(feature = "openrouter")]
#[gpui::test]
fn forget_drops_a_held_j_and_its_timer(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("keys-jk-forget");
    let (ws, mover, cx) = open(cx, true);
    show(Search, &ws, mover, cx);
    let field = ws.read_with(cx, |ws, _| ws.search.field.clone());
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = told.clone();
    let _sub = cx.update(|_, cx| cx.subscribe(&field, move |_, e: &crate::design::text_field::TextFieldEvent, _| if matches!(e, crate::design::text_field::TextFieldEvent::Changed) { seen.set(seen.get() + 1) }));
    keys("o a k", cx);
    let before = told.get();
    keys("j", cx);
    assert_eq!(told.get(), before, "the j is held back");
    field.update(cx, |f, cx| f.forget(cx));
    wait(2000, cx);
    assert_eq!(told.get(), before, "nothing told after it was forgotten");
    assert_eq!(field_text(Search, &ws, cx), "");
}
