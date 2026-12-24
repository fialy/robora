//! The breadcrumb's fit (`fit`, plain numbers) and, in a whole
//! `Workspace` on a temporary library, what it draws.

use super::{Fit, MIN_DIRECT, MIN_NAME, MIN_NOTE, PAD, Piece, fit};
use crate::app::Workspace;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use learning_skills_core::DocId;

const SEP: f32 = 5.;
const MORE: f32 = 12.;

fn names(f: &Fit) -> Vec<usize> {
    f.pieces.iter().filter_map(|p| if let Piece::Name { i, .. } = p { Some(*i) } else { None }).collect()
}

fn w(f: &Fit, i: usize) -> f32 {
    f.pieces.iter().find_map(|p| match p {
        Piece::Name { i: j, w, .. } if *j == i => Some(*w),
        _ => None,
    }).unwrap()
}

fn cut(f: &Fit) -> bool {
    f.pieces.iter().any(|p| matches!(p, Piece::Name { cut: true, .. }))
}

fn has_more(f: &Fit) -> bool {
    f.pieces.contains(&Piece::More)
}

/// 1. A very long open name with two parents, in a normal pane: both
/// parents show, at 64 pt or their whole length.
#[test]
fn a_long_note_keeps_both_parents() {
    for room in [500., 600., 800.] {
        let f = fit(&[110., 40., 2000.], room, SEP, MORE);
        assert_eq!(names(&f), [0, 1, 2], "at {room}");
        assert!(!has_more(&f));
        assert!(w(&f, 0) >= MIN_NAME - 0.01 && w(&f, 1) >= 40. - 0.01, "{f:?}");
        assert!((w(&f, 1) - 40.).abs() < 0.01, "a short parent stays whole: {f:?}");
        assert!(w(&f, 2) >= room / 2. - PAD, "the note keeps half: {f:?}");
        assert!(f.width(SEP, MORE) <= room + 0.5);
    }
}

/// 2. Eight long parents: the first, "…", the direct parent and the note;
/// the six others behind "…", top first.
#[test]
fn eight_parents_keep_the_first_and_the_direct_one() {
    let mut full = vec![150.; 8];
    full.push(300.);
    let f = fit(&full, 380., SEP, MORE);
    assert_eq!(names(&f), [0, 7, 8]);
    assert_eq!(f.pieces[1], Piece::More, "after the first parent");
    assert_eq!(f.hidden, [1, 2, 3, 4, 5, 6]);
}

/// Hiding goes from next to the first parent, one at a time.
#[test]
fn the_middle_goes_one_at_a_time_from_the_top() {
    let full = [150., 150., 150., 150., 300.];
    let wide = fit(&full, 2000., SEP, MORE);
    assert!(wide.hidden.is_empty() && !cut(&wide));
    let some = (300..2000).map(|r| fit(&full, r as f32, SEP, MORE)).find(|f| f.hidden == [1]);
    assert!(some.is_some_and(|f| names(&f) == [0, 2, 3, 4]), "one hidden: the one after the first");
}

/// 3. Every width from 200 to 1,200 pt: never wider than the strip, the
/// direct parent there down to its limit, nothing shortened when it fits.
#[test]
fn every_width_fits_and_keeps_the_direct_parent() {
    let chains: [&[f32]; 5] = [&[300., 200., 250., 180., 400.], &[60., 60., 700.], &[90., 1500.], &[30., 40., 50.], &[2000.]];
    for full in chains {
        let whole = full.iter().map(|f| f + PAD).sum::<f32>() + (full.len() - 1) as f32 * (SEP + 12.);
        let note = full.len() - 1;
        let direct_room = MORE + PAD + full.get(note.wrapping_sub(1)).map_or(0., |d| d.min(MIN_DIRECT)) + PAD + full[note].min(MIN_NOTE) + PAD + 2. * (SEP + 12.);
        for room in 200..=1200 {
            let room = room as f32;
            let f = fit(full, room, SEP, MORE);
            assert!(f.width(SEP, MORE) <= room + 0.5, "{full:?} at {room}: {f:?}");
            if whole <= room {
                assert!(!cut(&f) && f.hidden.is_empty(), "{full:?} at {room} fits whole: {f:?}");
            }
            if note >= 1 && room >= direct_room {
                assert!(names(&f).contains(&(note - 1)), "{full:?} at {room}: the direct parent: {f:?}");
            }
            assert!(names(&f).contains(&note), "the note is always there");
        }
    }
}

/// 4. Two parents, one, none.
#[test]
fn short_chains() {
    let one = fit(&[300., 900.], 300., SEP, MORE);
    assert_eq!(names(&one), [0, 1]);
    assert!(!has_more(&one));
    let none = fit(&[900.], 300., SEP, MORE);
    assert_eq!(names(&none), [0]);
    assert!(w(&none, 0) <= 300. - PAD + 0.01);
    assert_eq!(fit(&[], 300., SEP, MORE), Fit::default());
    // Below every limit: "…" and the note.
    let tiny = fit(&[300., 300., 900.], 150., SEP, MORE);
    assert_eq!(tiny.pieces[0], Piece::More);
    assert_eq!(names(&tiny), [2]);
    assert_eq!(tiny.hidden, [0, 1]);
}

// ---- in a window ----

/// The look's lock is taken first and let go last: the library's folder
/// goes before it (as on b3, 6942c7c).
fn guard(name: &str) -> impl Sized {
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("crumbs-{name}")), look)
}

fn open(cx: &mut TestAppContext, width: f32) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(width), px(800.)));
    cx.run_until_parked();
    (ws, cx)
}

/// A chain of notes titled `titles`, each under the one before; the last
/// open. Their ids.
fn chain(ws: &Entity<Workspace>, titles: &[&str], cx: &mut VisualTestContext) -> Vec<DocId> {
    let mut ids: Vec<DocId> = Vec::new();
    for t in titles {
        let parent = ids.last().copied();
        let id = ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.create_note(*t, parent).unwrap()));
        ids.push(id);
    }
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| crate::persistence::save_changes(&mut s.library)));
    let last = *ids.last().unwrap();
    ws.update_in(cx, |ws, window, cx| ws.open(last, window, cx));
    frames(cx);
    ids
}

/// Two frames: the room is the last frame's.
fn frames(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

fn crumb(id: DocId, cx: &mut VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(Box::leak(format!("crumb-{}", id.0).into_boxed_str()))
}

fn is_cut(id: DocId, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(Box::leak(format!("crumb-cut-{}", id.0).into_boxed_str())).is_some()
}

const LONG: &str = "A rather long parent name that goes on for a while";

/// 2, drawn: eight long parents in a narrow pane; "…" lists the six in
/// order, and a click there opens the right one.
#[gpui::test]
fn the_more_list_has_the_hidden_parents_and_opens_one(cx: &mut TestAppContext) {
    let _g = guard("more");
    let (ws, cx) = open(cx, 700.);
    let titles: Vec<String> = (1..=8).map(|i| format!("{LONG} {i}")).chain(["The note itself, with a long name too".to_string()]).collect();
    let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
    let ids = chain(&ws, &refs, cx);
    assert!(crumb(ids[0], cx).is_some(), "the first parent");
    assert!(crumb(ids[7], cx).is_some(), "the direct parent");
    assert!(crumb(ids[8], cx).is_some(), "the note");
    // Behind "…": the middle, from next to the first parent, none shown.
    let k = ids[1..7].iter().take_while(|id| crumb(**id, cx).is_none()).count();
    assert!(k >= 4, "most of the middle is hidden in this pane: {k}");
    assert!(ids[1 + k..7].iter().all(|id| crumb(*id, cx).is_some()), "the rest are shown");
    let more = cx.debug_bounds("crumb-more").expect("the \u{2026} button");
    cx.simulate_click(more.center(), Modifiers::none());
    frames(cx);
    let rows: Vec<f32> = ids[1..1 + k]
        .iter()
        .map(|id| cx.debug_bounds(Box::leak(format!("crumb-more-{}", id.0).into_boxed_str())).expect("listed").top().into())
        .collect();
    assert!(rows.windows(2).all(|w| w[0] < w[1]), "top first: {rows:?}");
    let third = cx.debug_bounds(Box::leak(format!("crumb-more-{}", ids[3].0).into_boxed_str())).unwrap();
    cx.simulate_click(third.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(ids[3]));
    assert!(ws.read_with(cx, |ws, _| ws.crumb_more.is_none()), "the list closed");
}

/// 1 and 3, drawn: a very long note keeps both its parents, and the row
/// is no wider than its strip at any window width.
#[gpui::test]
fn drawn_it_fits_its_strip(cx: &mut TestAppContext) {
    let _g = guard("fits");
    let (ws, cx) = open(cx, 1200.);
    let note = "An open note with a very long name indeed, far longer than any strip it could ever be shown in whole";
    let note = format!("{note}, {note}");
    let ids = chain(&ws, &["Mathematics", "Algebra", &note], cx);
    for width in [1000., 1200., 1400.] {
        cx.simulate_resize(size(px(width), px(800.)));
        frames(cx);
        let strip = ws.read_with(cx, |ws, _| ws.crumb_w.get());
        let (a, b, n) = (crumb(ids[0], cx).expect("parent 1"), crumb(ids[1], cx).expect("parent 2"), crumb(ids[2], cx).expect("the note"));
        assert!(f32::from(n.right() - a.left()) <= strip + 1., "at {width}: {} in {strip}", f32::from(n.right() - a.left()));
        assert!(!is_cut(ids[0], cx) || f32::from(a.size.width) >= MIN_NAME + PAD - 0.5);
        assert!(!is_cut(ids[1], cx) || f32::from(b.size.width) >= MIN_NAME + PAD - 0.5);
        assert!(is_cut(ids[2], cx), "the note is cut, with its whole name on hover");
    }
}

/// 4, drawn: Chinese, emoji and accents are measured; "Untitled" for none.
#[gpui::test]
fn other_scripts_are_measured(cx: &mut TestAppContext) {
    let _g = guard("scripts");
    let (ws, cx) = open(cx, 1200.);
    let cjk = cx.update(|_, cx| super::text_width("数学与代数", false, 13., cx));
    let latin = cx.update(|_, cx| super::text_width("abcde", false, 13., cx));
    // The test platform gives every character one width: counted by
    // characters, not by their bytes (15 here).
    assert!(cjk > 0. && (cjk - latin).abs() < 0.5, "{cjk} {latin}");
    let emoji = cx.update(|_, cx| super::text_width("🌱🌱", false, 13., cx));
    assert!(emoji > 0.);
    let ids = chain(&ws, &["Mathématiques", "数学与代数 🌱", ""], cx);
    let titles = ws.read_with(cx, |ws, cx| super::titles(ws, &ids, cx));
    assert_eq!(titles[2], "Untitled");
    for id in &ids {
        assert!(crumb(*id, cx).is_some(), "{id:?}");
    }
    assert!(!ids.iter().any(|id| is_cut(*id, cx)), "short names stay whole");
}

/// 5. A locked parent shows what the sidebar shows (its lock), in the
/// list too.
#[gpui::test]
fn a_locked_parent_shows_its_lock(cx: &mut TestAppContext) {
    let _g = guard("locked");
    let (ws, cx) = open(cx, 1200.);
    let ids = chain(&ws, &["Top", "Private", "Here"], cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[ids[1]], true).unwrap());
    frames(cx);
    let lock = cx.debug_bounds("ai-lock-badge").expect("a lock is drawn");
    let row = crumb(ids[1], cx).unwrap();
    assert!(row.contains(&lock.center()), "in the locked parent's crumb");
    assert_eq!(ws.read_with(cx, |ws, _| super::lock_icon(ws, ids[1])), Some("lock"), "the list row's mark");
    assert_eq!(ws.read_with(cx, |ws, _| super::lock_icon(ws, ids[0])), None);
    // The lock's room counts: whole, the name is that much wider.
    let fit = ws.read_with(cx, |ws, cx| super::layout(ws, &ids, &super::titles(ws, &ids, cx), cx));
    let plain = cx.update(|_, cx| super::text_width("Private", false, crate::design::shape::ui_text(), cx));
    assert_eq!(w(&fit, 1), plain + super::MARK_W, "{fit:?}");
}

/// 6. A name changed here or by sync, a move, and another size: right in
/// the next frame.
#[gpui::test]
fn changes_show_in_the_next_frame(cx: &mut TestAppContext) {
    let _g = guard("changes");
    let (ws, cx) = open(cx, 900.);
    let ids = chain(&ws, &["Short", "Mid", "Here"], cx);
    assert!(!is_cut(ids[0], cx));
    let long = format!("{LONG} {LONG} {LONG}");
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.get_mut(ids[0]).unwrap().title = learning_skills_core::RichText::plain(&long)));
    frames(cx);
    assert!(is_cut(ids[0], cx), "renamed long: cut at once");
    // Moved out from under "Mid": the chain is two.
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| assert!(s.library.move_doc(ids[2], Some(ids[0]), 0))));
    frames(cx);
    assert!(crumb(ids[1], cx).is_none(), "the old parent is gone from the path");
    assert!(crumb(ids[0], cx).is_some());
    // Another size: measured again.
    let a = cx.update(|_, cx| super::text_width("Here", true, 13., cx));
    let b = cx.update(|_, cx| super::text_width("Here", true, 14., cx));
    assert!(b > a, "{a} {b}");
}
