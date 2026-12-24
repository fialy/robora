//! The note's wheel goes to paced scrolling (`design::pace`), and the
//! list doesn't scroll by it too.

use crate::design::pace::TEST_PHASES;
use crate::editor::Editor;
use gpui::{Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| crate::editor::init(cx));
    let blocks = (0..200)
        .map(|i| {
            let mut b = Block::new(BlockId(100 + i), BlockKind::Text);
            b.text = RichText::plain(format!("Made-up line {i}."));
            b
        })
        .collect();
    let (ed, cx) = cx.add_window_view(|_, cx| {
        let mut ed = Editor::with_doc(cx, Document { blocks, ..Document::default() });
        ed.note_view = true;
        ed
    });
    cx.run_until_parked();
    (ed, cx)
}

fn top(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> f32 {
    ed.read_with(cx, |ed, _| -f32::from(ed.list.scroll_px_offset_for_scrollbar().y))
}

fn wheel(ed: &Entity<Editor>, dy: f32, phases: (usize, usize), lines: bool, cx: &mut VisualTestContext) {
    let at = ed.read_with(cx, |ed, _| ed.list.viewport_bounds().center());
    TEST_PHASES.set(Some(phases));
    let delta = if lines { ScrollDelta::Lines(point(0., dy)) } else { ScrollDelta::Pixels(point(px(0.), px(dy))) };
    let touch_phase = if phases.0 == 8 { TouchPhase::Ended } else { TouchPhase::Moved };
    cx.simulate_event(ScrollEvent { position: at, delta, modifiers: Modifiers::none(), touch_phase, ..Default::default() });
    TEST_PHASES.set(None);
}

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// Fingers: every point, at once, the lift-off's 0 included. (GPUI's
/// list drops a frame's deltas when that 0 comes with them; the test
/// platform draws after each event, so that loss shows only on a real
/// trackpad: 32–61 points a glide in his log of build 1000.)
#[gpui::test]
fn fingers_move_the_note_by_every_point(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    crate::design::pace::set_on(true);
    let from = top(&ed, cx);
    wheel(&ed, -10., (4, 0), false, cx);
    wheel(&ed, -32., (4, 0), false, cx);
    wheel(&ed, 0., (8, 0), false, cx);
    frame(cx);
    assert_eq!(top(&ed, cx) - from, 42., "every point");
    assert!(ed.read_with(cx, |ed, _| ed.pacer.borrow().running()), "the pacer took them, not the list");
}

/// A mouse wheel (lines, no phases) is the list's own, as before.
#[gpui::test]
fn a_mouse_wheel_scrolls_as_before(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    crate::design::pace::set_on(true);
    let from = top(&ed, cx);
    wheel(&ed, -3., (0, 0), true, cx);
    frame(cx);
    assert!(top(&ed, cx) > from, "the list scrolled by it");
    assert!(!ed.read_with(cx, |ed, _| ed.pacer.borrow().running()), "the pacer left it alone");
}

/// A glide asks for frames while it runs and none at rest.
#[gpui::test]
fn a_glide_runs_on_frames_then_rests(cx: &mut TestAppContext) {
    let (ed, cx) = open(cx);
    crate::design::pace::set_on(true);
    wheel(&ed, -20., (1, 0), false, cx);
    wheel(&ed, 0., (8, 0), false, cx);
    frame(cx);
    let lifted = top(&ed, cx);
    assert_eq!(lifted, 20.);
    for _ in 0..6 {
        wheel(&ed, -10., (0, 4), false, cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(17));
        frame(cx);
    }
    wheel(&ed, 0., (0, 8), false, cx);
    for _ in 0..10 {
        cx.executor().advance_clock(std::time::Duration::from_millis(17));
        frame(cx);
    }
    assert_eq!(top(&ed, cx), 80., "where the wheel put it");
    assert!(!ed.read_with(cx, |ed, _| ed.pacer.borrow().running()), "at rest");
}

// ---- the tail's follower through the editor (`docs/tasks/scroll-tail.md`) ----

use crate::design::pace::{FAST, glide::GLIDE};
use std::time::Duration;

/// Made-up paragraphs of mixed lengths, so blocks below the view are
/// measured as the note scrolls.
fn mixed_blocks() -> Vec<Block> {
    (0..300)
        .map(|i| {
            let mut b = Block::new(BlockId(1000 + i), BlockKind::Text);
            b.text = RichText::plain(format!("SYNC TEST paragraph {i}. {}", "Some made-up words to wrap. ".repeat((i % 7) as usize * 3)));
            b
        })
        .collect()
}

fn note_of(blocks: Vec<Block>, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| crate::editor::init(cx));
    let (ed, cx) = cx.add_window_view(|_, cx| {
        let mut ed = Editor::with_doc(cx, Document { blocks, ..Document::default() });
        ed.note_view = true;
        ed
    });
    cx.run_until_parked();
    (ed, cx)
}

fn preview_of(blocks: Vec<Block>, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| crate::editor::init(cx));
    let (ed, cx) = cx.add_window_view(|_, cx| {
        let mut ed = Editor::preview(cx);
        ed.set_blocks(blocks, cx);
        ed
    });
    cx.run_until_parked();
    (ed, cx)
}

/// One frame of a replay: the note's top; the blocks laid out then (their
/// ids, sorted) with the list's first block and its offset; how many
/// blocks have been laid out so far; and whether the glide is still fast.
type Drawn = (f32, (Vec<u64>, usize, f32), usize, bool);

/// His glide into `ed` at its own times (the test clock), a frame drawn
/// every 1/`hz` s; `each` may act at a frame (after it's drawn).
fn replay(ed: &Entity<Editor>, hz: f32, cx: &mut VisualTestContext, mut each: impl FnMut(f32, &Entity<Editor>, &mut VisualTestContext)) -> Vec<Drawn> {
    let tick = 1000. / hz;
    let (mut elapsed, mut next, mut fast, mut out) = (0f32, 0usize, true, Vec::new());
    let mut seen = std::collections::HashSet::new();
    let mut ms = 0f32;
    let clock = |to: f32, elapsed: &mut f32, cx: &mut VisualTestContext| {
        if to > *elapsed {
            cx.executor().advance_clock(Duration::from_secs_f32((to - *elapsed) / 1000.));
            *elapsed = to;
        }
    };
    while ms <= GLIDE.last().unwrap().0 + 400. {
        while next < GLIDE.len() && GLIDE[next].0 <= ms {
            let (t, dy, ph, mo) = GLIDE[next];
            clock(t, &mut elapsed, cx);
            if mo != 0 && dy != 0. {
                fast = dy.abs() > FAST;
            }
            wheel(ed, dy, (ph as usize, mo as usize), false, cx);
            next += 1;
        }
        clock(ms, &mut elapsed, cx);
        frame(cx);
        each(ms, ed, cx);
        let laid = ed.read_with(cx, |ed, _| {
            let mut ids: Vec<u64> = ed.text_cache.borrow().keys().map(|b| b.0).collect();
            ids.sort();
            let lt = ed.list.logical_scroll_top();
            (ids, lt.item_ix, f32::from(lt.offset_in_item))
        });
        seen.extend(laid.0.iter().copied());
        out.push((top(ed, cx), laid, seen.len(), fast));
        ms += tick;
    }
    out
}

/// 6. Over blocks not measured yet: while the glide is fast, paced draws
/// the note exactly where raw does, and the same blocks are measured by
/// then (the crawl the owner saw on 1016 can't happen).
#[gpui::test]
fn into_unmeasured_blocks_the_fast_part_is_the_raw_path(cx: &mut TestAppContext) {
    let run = |on: bool, cx: &mut TestAppContext| {
        let (ed, cx) = note_of(mixed_blocks(), cx);
        crate::design::pace::set_on(on);
        replay(&ed, 120., cx, |_, _, _| {})
    };
    let raw = run(false, cx);
    let paced = run(true, cx);
    let fast: Vec<_> = raw.iter().zip(&paced).take_while(|(r, _)| r.3).collect();
    assert!(fast.len() > 20, "the fast part ({} frames)", fast.len());
    let (first, last) = (fast[0].0.2, fast.last().unwrap().0.2);
    eprintln!("blocks laid out so far: {first} at the start, {last} at the end of the fast part");
    assert!(last > first + 10, "blocks not measured before are measured on the way");
    for (i, (r, p)) in fast.iter().enumerate() {
        assert_eq!((p.0, &p.1, p.2), (r.0, &r.1, r.2), "frame {i}: the same top, the same blocks at the same place, measured in the same order");
    }
    assert_eq!(paced.last().unwrap().0, raw.last().unwrap().0, "and it ends where raw ends");
}

/// 8. The link preview paces its own wheel exactly as a note does.
#[gpui::test]
fn the_preview_paces_as_the_note_does(cx: &mut TestAppContext) {
    let note = {
        let (ed, cx) = note_of(mixed_blocks(), cx);
        crate::design::pace::set_on(true);
        replay(&ed, 120., cx, |_, _, _| {})
    };
    let (ed, cx) = preview_of(mixed_blocks(), cx);
    crate::design::pace::set_on(true);
    let preview = replay(&ed, 120., cx, |_, _, _| {});
    let tops = |v: &[Drawn]| v.iter().map(|d| d.0).collect::<Vec<_>>();
    assert_eq!(tops(&preview), tops(&note), "the same path, frame by frame");
    let tail_moves = note.windows(2).filter(|w| !w[1].3 && w[1].0 != w[0].0).count();
    assert!(tail_moves > 20, "the tail was paced ({tail_moves} moves)");
}

/// 9. Off: the raw path exactly (the events' own sum at each frame).
#[gpui::test]
fn switched_off_it_is_the_raw_path(cx: &mut TestAppContext) {
    let (ed, cx) = note_of(mixed_blocks(), cx);
    crate::design::pace::set_on(false);
    let mut sums = Vec::new();
    let drawn = replay(&ed, 120., cx, |ms, _, _| sums.push(-GLIDE.iter().filter(|e| e.0 <= ms).map(|e| e.1).sum::<f32>()));
    for (i, (d, s)) in drawn.iter().zip(&sums).enumerate() {
        assert_eq!(d.0, *s, "frame {i}");
    }
}

/// 7. In the tail, a jump (a link, a Vim key: anything that moves the
/// note) wins: the note stays where it put it. A mouse wheel stops the
/// follower too, and scrolls as the list's own.
#[gpui::test]
fn in_the_tail_a_jump_or_a_wheel_stops_it(cx: &mut TestAppContext) {
    for how in ["jump", "wheel"] {
        let (ed, cx) = note_of(mixed_blocks(), cx);
        crate::design::pace::set_on(true);
        let mut at = None;
        let drawn = replay(&ed, 120., cx, |ms, ed, cx| {
            if at.is_none() && ms >= 950. {
                match how {
                    "jump" => ed.update(cx, |ed, _| ed.list.scroll_to(gpui::ListOffset { item_ix: 20, offset_in_item: px(0.) })),
                    _ => wheel(ed, -3., (0, 0), true, cx),
                }
                frame(cx);
                at = Some(top(ed, cx));
            }
        });
        let held = at.unwrap();
        // The frame it acted at is the first at or past 950 ms.
        let i = (950f32 / (1000. / 120.)).ceil() as usize;
        assert_ne!(drawn[i - 1].0, held, "{how}: it moved the note");
        assert!(drawn[i..].iter().all(|d| d.0 == held), "{how}: the note stays where it put it");
        assert!(!ed.read_with(cx, |ed, _| ed.pacer.borrow().running()), "{how}: the follower stopped");
    }
}
