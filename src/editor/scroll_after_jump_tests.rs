//! A jump leaves room above its target: the list's place is a row and a
//! distance under zero into it, and stays so through every layout until
//! something scrolls. GPUI's `ListState::scroll_by` from such a place
//! panics ("cannot seek backward") for a short way down, and for any way
//! when the place is above the note's top. `Editor::scroll_list_by` is
//! the scroll that doesn't, and lands where `scroll_by` should have.

use crate::design::pace::TEST_PHASES;
use crate::editor::Editor;
use gpui::{Entity, Focusable, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};
use std::time::Duration;

fn blocks() -> Vec<Block> {
    (0..200)
        .map(|i| {
            let mut b = Block::new(BlockId(100 + i), BlockKind::Text);
            b.text = RichText::plain(format!("Made-up line {i}."));
            b
        })
        .collect()
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::editor::vim::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| {
        let mut ed = Editor::with_doc(cx, Document { blocks: blocks(), ..Document::default() });
        ed.note_view = true;
        ed
    });
    cx.run_until_parked();
    (ed, cx)
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// How far down the note the window's top is.
fn top(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| -f32::from(ed.list.scroll_px_offset_for_scrollbar().y))
}

/// The list's place: its first row and how far into it.
fn place(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (usize, f32) {
    let at = ed.read_with(cx, |ed, _| ed.list.logical_scroll_top());
    (at.item_ix, f32::from(at.offset_in_item))
}

fn by(ed: &Entity<Editor>, d: f32, cx: &mut VisualTestContext) {
    ed.read_with(cx, |ed, _| ed.scroll_list_by(px(d)));
}

/// The AI's "look here" (and a followed block link): to block 80, 48
/// points of room above it.
fn jump(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    assert!(ed.update(cx, |ed, cx| ed.light_blocks(vec![BlockId(180)], Duration::from_secs(2), cx)));
}

fn wheel(ed: &Entity<Editor>, dy: f32, phases: (usize, usize), cx: &mut VisualTestContext) {
    let at = ed.read_with(cx, |ed, _| ed.list.viewport_bounds().center());
    TEST_PHASES.set(Some(phases));
    let touch_phase = if phases.0 == 8 { TouchPhase::Ended } else { TouchPhase::Moved };
    cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), modifiers: Modifiers::none(), touch_phase, ..Default::default() });
    TEST_PHASES.set(None);
}

/// (a) A short way down right after the jump, before any frame: within
/// the room above the target, then across its top.
#[gpui::test]
fn a_short_way_down_right_after_a_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    jump(&ed, cx);
    assert_eq!(place(&ed, cx), (81, -48.));
    let from = top(&ed, cx);
    by(&ed, 10., cx);
    assert_eq!(place(&ed, cx), (81, -38.), "still in the room above the block");
    assert_eq!(top(&ed, cx), from + 10.);
    by(&ed, 38., cx);
    assert_eq!(place(&ed, cx), (81, 0.), "the block at the top");
    by(&ed, -5., cx);
    by(&ed, 5., cx);
    assert_eq!(top(&ed, cx), from + 48.);
    frame(cx);
    assert_eq!(top(&ed, cx), from + 48., "the layout leaves it there");
}

/// The room is still there frames later (no layout takes it away), and
/// one scroll may take the note out of it and beyond.
#[gpui::test]
fn a_short_way_down_frames_after_a_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    jump(&ed, cx);
    for _ in 0..3 {
        frame(cx);
    }
    assert_eq!(place(&ed, cx), (81, -48.), "three layouts on, the place is still under zero");
    let from = top(&ed, cx);
    by(&ed, 10., cx);
    assert_eq!(top(&ed, cx), from + 10.);
    frame(cx);
    assert_eq!(top(&ed, cx), from + 10.);
    by(&ed, 100., cx);
    assert_eq!(top(&ed, cx), from + 110., "out of the room in one go");
    let (row, into) = place(&ed, cx);
    assert!(row > 81 && into >= 0., "{row} {into}");
}

/// Up from the room goes up as it always did.
#[gpui::test]
fn up_after_a_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    jump(&ed, cx);
    frame(cx);
    let from = top(&ed, cx);
    by(&ed, -30., cx);
    assert_eq!(top(&ed, cx), from - 30.);
    let (row, into) = place(&ed, cx);
    assert!(row < 81 && into >= 0., "{row} {into}");
}

/// The room reaching above the note's top (a jump to the first block,
/// under a title row shorter than the room): `scroll_by` panics there
/// for ANY distance that ends above the top, up or down. The note stops
/// at its top, as `scroll_by` means it to.
#[gpui::test]
fn from_above_the_notes_top(cx: &mut TestAppContext) {
    for d in [-5., 5., 30., 60., 0.] {
        let (ed, cx) = open(cx);
        assert!(ed.update(cx, |ed, cx| ed.light_blocks(vec![BlockId(100)], Duration::from_secs(2), cx)));
        frame(cx);
        assert_eq!(place(&ed, cx), (1, -48.));
        let from = top(&ed, cx);
        assert!(from < 0. && from > -48., "the title row is shorter than the room: {from}");
        by(&ed, d, cx);
        // By nothing: nothing moves, as with `scroll_by`.
        let to = if d == 0. { from } else { (from + d).max(0.) };
        assert_eq!(top(&ed, cx), to, "by {d}");
        frame(cx);
        assert_eq!(top(&ed, cx), to, "by {d}, drawn");
    }
}

/// (b) The same after the search's jump to its first marked block (24
/// points of room).
#[gpui::test]
fn a_short_way_down_after_the_searchs_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, _| ed.mark_words(&["80".to_string()]));
    assert_eq!(place(&ed, cx), (81, -24.));
    let from = top(&ed, cx);
    by(&ed, 10., cx);
    assert_eq!(top(&ed, cx), from + 10.);
    frame(cx);
    // (The frame measured rows above: the same place, another distance.)
    assert_eq!(place(&ed, cx), (81, -14.));
    let from = top(&ed, cx);
    by(&ed, 10., cx);
    by(&ed, 10., cx);
    assert_eq!(top(&ed, cx), from + 20.);
    assert_eq!(place(&ed, cx), (81, 6.));
}

/// (c) A glide still running from the trackpad when the jump comes: the
/// jump wins and the glide is over (its later points move nothing). The
/// next touch scrolls from the jump's place, by every point: the short
/// way down, from `pace_frame` in `render`, that quit the app.
#[gpui::test]
fn a_glide_running_when_the_jump_comes(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    crate::design::pace::set_on(true);
    wheel(&ed, -20., (1, 0), cx);
    wheel(&ed, 0., (8, 0), cx);
    frame(cx);
    for _ in 0..3 {
        wheel(&ed, -10., (0, 4), cx);
        cx.executor().advance_clock(Duration::from_millis(17));
        frame(cx);
    }
    assert!(ed.read_with(cx, |ed, _| ed.pacer.borrow().running()), "the glide runs");
    jump(&ed, cx);
    let from = top(&ed, cx);
    for _ in 0..3 {
        wheel(&ed, -10., (0, 4), cx);
        cx.executor().advance_clock(Duration::from_millis(17));
        frame(cx);
    }
    assert_eq!(top(&ed, cx), from, "the jump won; the old glide's points are dropped");
    assert_eq!(place(&ed, cx), (81, -48.));
    // Fingers again, slowly: 10 points, then 4, then a glide of 3 × 10.
    wheel(&ed, -10., (4, 0), cx);
    frame(cx);
    assert_eq!(top(&ed, cx), from + 10.);
    wheel(&ed, -4., (4, 0), cx);
    wheel(&ed, 0., (8, 0), cx);
    frame(cx);
    assert_eq!(top(&ed, cx), from + 14.);
    for _ in 0..3 {
        wheel(&ed, -10., (0, 4), cx);
        cx.executor().advance_clock(Duration::from_millis(17));
        frame(cx);
    }
    wheel(&ed, 0., (0, 8), cx);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(17));
        frame(cx);
    }
    assert_eq!(top(&ed, cx), from + 44., "every point, from where the jump put the note");
}

/// The jump coming while the fingers are still on the trackpad, moving.
#[gpui::test]
fn fingers_moving_when_the_jump_comes(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    crate::design::pace::set_on(true);
    wheel(&ed, -20., (1, 0), cx);
    frame(cx);
    wheel(&ed, -6., (4, 0), cx);
    frame(cx);
    jump(&ed, cx);
    let from = top(&ed, cx);
    wheel(&ed, -6., (4, 0), cx);
    frame(cx);
    wheel(&ed, -6., (4, 0), cx);
    frame(cx);
    assert_eq!(top(&ed, cx), from + 12.);
}

/// (d) A jump, then the caret's reveal for a caret already on screen,
/// a little under the bottom margin: a few points down.
#[gpui::test]
fn the_carets_reveal_after_a_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    jump(&ed, cx);
    frame(cx);
    let (from, at) = (top(&ed, cx), place(&ed, cx));
    assert_eq!(at, (81, -48.));
    // The first laid-out line whose bottom is past the margin (40) above
    // the window's bottom: the reveal moves by less than a line.
    let (id, d) = ed.read_with(cx, |ed, _| {
        let view = ed.list.viewport_bounds();
        let cache = ed.text_cache.borrow();
        (181u64..300)
            .filter_map(|i| {
                let l = cache.get(&BlockId(i))?;
                let c = l.caret_position(0, false);
                let d = f32::from(c.y + l.line_height - (view.bottom() - px(40.)));
                (d > 0.).then_some((BlockId(i), d))
            })
            .next()
            .expect("a line near the window's bottom")
    });
    assert!(d > 0. && d < 48., "a short way: {d}");
    ed.update(cx, |ed, cx| ed.caret_to(Pos { block: id, offset: 0 }, cx));
    frame(cx);
    frame(cx);
    assert!((top(&ed, cx) - (from + d)).abs() < 0.01, "{} is {from} + {d}", top(&ed, cx));
}

/// Vim's ⌃E (one line down) right after a jump.
#[gpui::test]
fn vims_line_down_after_a_jump(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: BlockId(185), offset: 0 }));
        let f = ed.focus_handle(cx);
        window.focus(&f, cx);
    });
    jump(&ed, cx);
    frame(cx);
    let from = top(&ed, cx);
    cx.simulate_keystrokes("ctrl-e");
    cx.run_until_parked();
    let line = top(&ed, cx) - from;
    assert!((20. ..48.).contains(&line), "one line, shorter than the room: {line}");
}

/// A place kept for the session keeps the room (the distance under
/// zero), so the note can meet it again long after the jump.
#[gpui::test]
fn a_restored_place_scrolls_too(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    jump(&ed, cx);
    frame(cx);
    let kept = ed.read_with(cx, |ed, _| ed.place());
    assert_eq!(kept.scroll, Some((BlockId(180), -48.)));
    by(&ed, 300., cx);
    frame(cx);
    ed.update(cx, |ed, _| ed.restore_place(kept));
    let from = top(&ed, cx);
    by(&ed, 12., cx);
    assert_eq!(top(&ed, cx), from + 12.);
}
