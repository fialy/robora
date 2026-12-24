//! The text cursor's blink, in a whole `Workspace` by the test's clock.

use super::{CARETS, SOLID, ticking};
use crate::app::Workspace;
use gpui::{Entity, EntityInputHandler, Focusable, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A note "SYNC TEST blink" of forty lines, open, the caret in the first.
fn open(cx: &mut TestAppContext, vim: bool) -> (Entity<Workspace>, &mut VisualTestContext) {
    SOLID.set(false);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|window, _| window.activate_window());
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| {
            let id = sh.library.create_note("SYNC TEST blink", None).unwrap();
            let text: String = (0..40).map(|i| format!("Line {i} of it\n\n")).collect();
            sh.library.get_mut(id).unwrap().blocks = learning_skills_core::format::markdown::from_markdown(&text);
            id
        });
        ws.open(id, window, cx);
        ws.editor.update(cx, |ed, cx| {
            ed.set_vim(vim, false, cx);
            let first = ed.core.doc.blocks[0].id;
            ed.restore_place(crate::session::Place { caret: Some((first, 3)), scroll: None });
            window.focus(&ed.focus_handle(cx), cx);
        });
    });
    cx.run_until_parked();
    // The rows know the caret from here on.
    ws.update(cx, |ws, cx| ws.editor.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    (ws, cx)
}

/// The caret as it's on the screen: `None`, no caret.
fn caret(cx: &mut VisualTestContext) -> Option<bool> {
    CARETS.with_borrow_mut(|c| c.clear());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    CARETS.with_borrow(|c| {
        let mut places: Vec<_> = c.iter().map(|(view, block, _)| (*view, *block)).collect();
        places.dedup();
        assert!(places.len() <= 1, "one caret at most: {c:?}");
        c.last().map(|c| c.2)
    })
}

fn wait(n: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(ms(n));
    cx.run_until_parked();
}

fn runs(cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| ticking(cx))
}

/// On, off, on; then `act`, and solid for half a second from there.
#[track_caller]
fn blinks_and_is_solid_after(cx: &mut VisualTestContext, act: impl Fn(&mut VisualTestContext)) {
    act(cx);
    assert_eq!(caret(cx), Some(true));
    wait(499, cx);
    assert_eq!(caret(cx), Some(true), "half a second");
    wait(1, cx);
    assert_eq!(caret(cx), Some(false), "then off");
    wait(500, cx);
    assert_eq!(caret(cx), Some(true), "and on");
    wait(700, cx);
    assert_eq!(caret(cx), Some(false));
    act(cx);
    assert_eq!(caret(cx), Some(true), "at once");
    wait(499, cx);
    assert_eq!(caret(cx), Some(true), "counted from there");
    wait(1, cx);
    assert_eq!(caret(cx), Some(false));
}

fn guard(name: &str) -> impl Sized {
    // The look first, and let go last: the folder goes while it's held.
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("blink-{name}")), look)
}

fn block_at(ws: &Entity<Workspace>, i: usize, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    ws.read_with(cx, |ws, cx| {
        let ed = ws.editor.read(cx);
        let b = ed.block_bounds(ed.core.doc.blocks[i].id).expect("drawn");
        point(b.left() + px(10.), b.center().y)
    })
}

#[gpui::test]
fn a_note_blinks_and_keys_and_clicks_keep_it_solid(cx: &mut TestAppContext) {
    let _g = guard("note");
    let (ws, cx) = open(cx, false);
    for key in ["x", "right", "down", "backspace", "escape"] {
        blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes(key));
    }
    // The same place again too, so nothing moves.
    let at = block_at(&ws, 2, cx);
    blinks_and_is_solid_after(cx, |cx| cx.simulate_click(at, Modifiers::none()));
    // Text from an input method or dictation, with no key.
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    blinks_and_is_solid_after(cx, |cx| {
        ed.update_in(cx, |ed, window, cx| ed.replace_text_in_range(None, "é", window, cx));
        cx.run_until_parked();
    });
    // A key held down.
    for _ in 0..30 {
        cx.simulate_keystrokes("a");
        wait(90, cx);
        assert_eq!(caret(cx), Some(true));
    }
}

#[gpui::test]
fn vim_blinks_in_normal_and_in_insert(cx: &mut TestAppContext) {
    let _g = guard("vim");
    let (_ws, cx) = open(cx, true);
    // `h`, and half a command, which changes nothing in the note.
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("h"));
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("2"));
    cx.simulate_keystrokes("escape i");
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("x"));
}

#[gpui::test]
fn only_what_has_the_keys_in_the_window_in_front_blinks(cx: &mut TestAppContext) {
    let _g = guard("front");
    let (ws, cx) = open(cx, false);
    wait(500, cx);
    assert_eq!((caret(cx), runs(cx)), (Some(false), true));
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!((caret(cx), runs(cx)), (Some(true), false), "behind: solid, and no timer");
    wait(5000, cx);
    assert_eq!((caret(cx), runs(cx)), (Some(true), false));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(caret(cx), Some(true));
    wait(500, cx);
    assert_eq!(caret(cx), Some(false), "in front: it blinks again");

    // The AI's box takes the keys: its caret only (`caret` checks "one").
    ws.update_in(cx, |ws, window, cx| {
        ws.agent_open = true;
        let f = ws.agent_field.focus_handle(cx);
        window.focus(&f, cx);
        cx.notify();
    });
    cx.run_until_parked();
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("x"));
}

#[gpui::test]
fn no_timer_without_a_caret(cx: &mut TestAppContext) {
    let _g = guard("none");
    let (ws, cx) = open(cx, false);
    let ends = |why: &str, cx: &mut VisualTestContext| {
        wait(500, cx);
        wait(500, cx);
        assert!(!runs(cx), "{why}");
        // Nothing blinks later on either. (After a scroll the frames don't
        // stop in a test: the scrollbar's fade reads the real clock.)
        CARETS.with_borrow_mut(|c| c.clear());
        wait(5000, cx);
        assert!(!runs(cx) && CARETS.with_borrow(|c| c.iter().all(|c| c.2)), "{why}");
    };
    cx.simulate_keystrokes("shift-right");
    assert_eq!(caret(cx), None);
    ends("a selection", cx);
    let drawn = crate::app::RENDERS.with(|r| r.get());
    wait(5000, cx);
    assert_eq!(crate::app::RENDERS.with(|r| r.get()), drawn, "nothing is drawn again");
    cx.simulate_keystrokes("right");
    assert_eq!((caret(cx), runs(cx)), (Some(true), true));
    // Scrolled out of view: its row isn't drawn, or drawn outside.
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    ed.update(cx, |ed, cx| {
        let last = ed.core.doc.blocks.last().unwrap().id;
        let caret = ed.place().caret;
        ed.restore_place(crate::session::Place { caret, scroll: Some((last, 0.)) });
        cx.notify();
    });
    cx.run_until_parked();
    ends("out of view", cx);
    // A composition keeps it solid.
    cx.simulate_keystrokes("down");
    ed.update_in(cx, |ed, window, cx| ed.replace_and_mark_text_in_range(None, "´", None, window, cx));
    cx.run_until_parked();
    for _ in 0..6 {
        wait(250, cx);
        assert_eq!(caret(cx), Some(true), "composing");
    }
}

#[gpui::test]
fn after_a_minute_it_rests_until_a_key(cx: &mut TestAppContext) {
    let _g = guard("rest");
    let (_ws, cx) = open(cx, false);
    cx.simulate_keystrokes("x");
    for _ in 0..119 {
        wait(500, cx);
    }
    assert_eq!((caret(cx), runs(cx)), (Some(false), true), "still going");
    wait(500, cx);
    assert_eq!((caret(cx), runs(cx)), (Some(true), false), "a minute: solid, no timer");
    let drawn = crate::app::RENDERS.with(|r| r.get());
    wait(60_000, cx);
    assert_eq!(crate::app::RENDERS.with(|r| r.get()), drawn, "and nothing is drawn");
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("x"));
}

/// A blink isn't a change: whoever watches the note hears nothing, and
/// nothing is written.
#[gpui::test]
fn a_blink_tells_nobody_and_saves_nothing(cx: &mut TestAppContext) {
    let _g = guard("quiet");
    let (ws, cx) = open(cx, false);
    wait(5000, cx);
    let heard = Rc::new(Cell::new(0));
    let (ed, shared) = ws.read_with(cx, |ws, _| (ws.editor.clone(), ws.shared.clone()));
    let _subs = gpui::TestAppContext::update(cx, |cx| {
        let (a, b, c) = (heard.clone(), heard.clone(), heard.clone());
        [
            cx.observe(&ed, move |_, _| a.set(a.get() + 1)),
            cx.observe(&ws, move |_, _| b.set(b.get() + 1)),
            cx.observe(&shared, move |_, _| c.set(c.get() + 1)),
        ]
    });
    let version = || {
        let mut v = 0i64;
        crate::persistence::with_conn(|c| v = c.query_row("SELECT total_changes()", [], |r| r.get(0)).unwrap());
        v
    };
    let (before, drawn) = (version(), crate::app::RENDERS.with(|r| r.get()));
    for _ in 0..10 {
        wait(500, cx);
    }
    assert_eq!(heard.get(), 0);
    assert_eq!(version(), before);
    assert_eq!(crate::app::RENDERS.with(|r| r.get()) - drawn, 10, "one frame a blink");
}

#[gpui::test]
fn two_panes_on_one_note_have_one_caret(cx: &mut TestAppContext) {
    let _g = guard("panes");
    let (ws, cx) = open(cx, false);
    ws.update_in(cx, |ws, window, cx| ws.split_with(ws.current.unwrap(), crate::app::panes::Side::Right, window, cx));
    cx.run_until_parked();
    blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes("x"));
}

/// macOS's "Prefer non-blinking cursor".
#[gpui::test]
fn it_stays_solid_if_the_mac_says_so(cx: &mut TestAppContext) {
    let _g = guard("mac");
    let (_ws, cx) = open(cx, false);
    SOLID.set(true);
    cx.simulate_keystrokes("x");
    for _ in 0..4 {
        assert_eq!(caret(cx), Some(true));
        wait(500, cx);
    }
    assert!(!runs(cx));
    SOLID.set(false);
}

/// A text field: the same, from the same code.
#[gpui::test]
fn a_field_blinks_rests_and_stops_behind(cx: &mut TestAppContext) {
    let _g = guard("field");
    let (ws, cx) = open(cx, false);
    ws.update_in(cx, |ws, window, cx| crate::search_overlay::open_search(ws, window, cx));
    cx.run_until_parked();
    for key in ["x", "left"] {
        blinks_and_is_solid_after(cx, |cx| cx.simulate_keystrokes(key));
    }
    // A click where the caret already is.
    let id = ws.read_with(cx, |ws, _| ws.search.field.entity_id());
    let at = cx.debug_bounds(Box::leak(format!("text-field-{id}").into_boxed_str())).expect("the field").center();
    blinks_and_is_solid_after(cx, |cx| cx.simulate_click(at, Modifiers::none()));
    cx.simulate_keystrokes("x");
    for _ in 0..120 {
        wait(500, cx);
    }
    assert_eq!((caret(cx), runs(cx)), (Some(true), false), "a minute");
    cx.simulate_keystrokes("x");
    wait(500, cx);
    assert_eq!((caret(cx), runs(cx)), (Some(false), true));
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!((caret(cx), runs(cx)), (Some(true), false), "behind");
}
