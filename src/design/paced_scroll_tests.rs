//! The follower on plain scroll views (scroll-views-settle.md, tests 1–5):
//! his recorded glide replayed into a real view through the window, at
//! its own times, drawn at 120 Hz and 60 Hz; the same evenness bounds as
//! the editor's tail (`pace_tail_tests`). Made-up content only.

use crate::design::pace::glide::GLIDE;
use crate::design::pace::tests::tail::{Frame, still, tail, uneven};
use crate::design::pace::{FAST, TEST_PHASES};
use gpui::{Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, VisualTestContext, point, px};
use std::time::Duration;

/// His glide over `at`, the switch `paced`; per drawn frame where the view
/// is (`top`), where the wheel has put it (its sum from where it started),
/// and whether the glide is still fast. `each`: run before each frame
/// (content arriving, a jump), with the frame's time.
pub(crate) fn replay(
    cx: &mut VisualTestContext,
    at: Point<Pixels>,
    hz: f32,
    paced: bool,
    top: &dyn Fn(&mut VisualTestContext) -> f32,
    each: &mut dyn FnMut(&mut VisualTestContext, f32),
) -> Vec<Frame> {
    crate::design::pace::set_on(paced);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    let start = top(cx);
    let tick = 1000. / hz;
    let (mut elapsed, mut next, mut ms, mut fast, mut raw, mut out) = (0f32, 0usize, 0f32, true, start, Vec::new());
    while ms <= GLIDE.last().unwrap().0 + 400. {
        while next < GLIDE.len() && GLIDE[next].0 <= ms {
            let (t, dy, ph, mo) = GLIDE[next];
            if t > elapsed {
                cx.executor().advance_clock(Duration::from_secs_f32((t - elapsed) / 1000.));
                elapsed = t;
            }
            raw -= dy;
            if mo != 0 && dy != 0. {
                fast = dy.abs() > FAST;
            }
            TEST_PHASES.set(Some((ph as usize, mo as usize)));
            let touch_phase = if ph == 8 { TouchPhase::Ended } else { TouchPhase::Moved };
            cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), modifiers: Modifiers::none(), touch_phase, ..Default::default() });
            TEST_PHASES.set(None);
            next += 1;
        }
        if ms > elapsed {
            cx.executor().advance_clock(Duration::from_secs_f32((ms - elapsed) / 1000.));
            elapsed = ms;
        }
        each(cx, ms);
        // The frame the view asked for, as the Mac delivers it, and drawn.
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
        });
        cx.run_until_parked();
        out.push(Frame { ms, top: top(cx), raw, fast });
        ms += tick;
    }
    crate::design::pace::set_on(false);
    out
}

/// The tail's numbers, for the messages: still frames of the last 0.6 s
/// and the longest still run, uneven places, single device pixels.
pub(crate) fn report(frames: &[Frame], hz: f32) -> String {
    let n = (hz * 0.6) as usize;
    let (s, l) = still(tail(frames), n);
    let (bad, single) = uneven(frames);
    format!("{hz} Hz: still {s} of the last {n}, longest run {l}; uneven {bad}; single dp at the slow end: {single}")
}

/// Even as a note's tail: no uneven place, one device pixel a move at
/// the slow end, and it ends exactly where the wheel stopped.
pub(crate) fn assert_even(frames: &[Frame], hz: f32, what: &str) {
    let (bad, single) = uneven(frames);
    let r = report(frames, hz);
    eprintln!("{what}, {r}");
    assert_eq!(bad, 0, "{what}, {r}");
    assert!(single, "{what}, {r}");
    let last = frames.last().unwrap();
    assert!((last.top - last.raw).abs() < 1e-3, "{what}: ends at the wheel's sum ({} vs {})", last.top, last.raw);
}

/// Without the switch: where the wheel put it, every frame (today's path).
pub(crate) fn assert_raw(frames: &[Frame], what: &str) {
    for f in frames {
        assert!((f.top - f.raw).abs() < 1e-3, "{what} at {} ms: {} vs the wheel's {}", f.ms, f.top, f.raw);
    }
}

// ---- the AI panel's transcript (`agent_scroll`) ----

mod panel {
    use super::*;
    use crate::agent_panel::{ClaudeEvent, Line};
    use crate::app::Workspace;
    use crate::chat::RunEvent;
    use gpui::{Entity, TestAppContext, size};

    /// The panel open over a long made-up chat, settled.
    fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
        crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
        cx.update(|cx| {
            crate::app::init(cx);
            crate::editor::init(cx);
        });
        let (ws, cx) = cx.add_window_view(Workspace::new_in);
        cx.simulate_resize(size(px(1400.), px(900.)));
        ws.update(cx, |ws, cx| {
            ws.agent_open = true;
            ws.chat.update(cx, |c, cx| {
                for i in 0..60 {
                    c.push(Line::User(format!("SYNC TEST question {i}: what does this say?")), cx);
                    let para = "Made-up words for a long reply, so it wraps over a few lines in the panel. ".repeat(3);
                    c.push(Line::Assistant(format!("## Reply {i}\n\n{para}\n\n- one\n- two\n\n{para}")), cx);
                }
            });
            cx.notify();
        });
        for _ in 0..4 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        (ws, cx)
    }

    fn top_of(ws: &Entity<Workspace>) -> impl Fn(&mut VisualTestContext) -> f32 {
        let ws = ws.clone();
        move |cx| ws.read_with(cx, |ws, _| -f32::from(ws.agent_scroll.offset().y))
    }

    /// From a third of the way down, not following; his glide over it.
    fn glide(ws: &Entity<Workspace>, cx: &mut VisualTestContext, hz: f32, paced: bool, each: &mut dyn FnMut(&mut VisualTestContext, f32)) -> Vec<Frame> {
        let max = ws.read_with(cx, |ws, _| f32::from(ws.agent_scroll.max_offset().y));
        assert!(max > 3000., "the chat is long enough ({max})");
        ws.update(cx, |ws, cx| {
            ws.agent_follow = false;
            ws.agent_scroll.set_offset(point(px(0.), px(-max / 3.)));
            cx.notify();
        });
        cx.run_until_parked();
        let at = cx.debug_bounds("agent-scroll").expect("the transcript").center();
        replay(cx, at, hz, paced, &top_of(ws), each)
    }

    /// 1. A finished chat: his glide ends as evenly as a note's.
    #[gpui::test]
    fn the_panel_glide_ends_evenly(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-even");
        let (ws, cx) = open(cx);
        for hz in [120., 60.] {
            let frames = glide(&ws, cx, hz, true, &mut |_, _| {});
            assert_even(&frames, hz, "the AI panel");
        }
    }

    /// 2. The switch off: where the wheel put it, every frame, as today.
    #[gpui::test]
    fn the_panel_with_the_switch_off_is_todays_path(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-off");
        let (ws, cx) = open(cx);
        let frames = glide(&ws, cx, 120., false, &mut |_, _| {});
        assert_raw(&frames, "the AI panel, off");
    }

    /// 3. A reply streaming in below while you glide, scrolled up: the
    /// tail is as even, and the reply isn't followed.
    #[gpui::test]
    fn a_reply_growing_below_doesnt_disturb_the_tail(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-streaming");
        let (ws, cx) = open(cx);
        let (tx, rx) = async_channel::unbounded();
        ws.update(cx, |ws, cx| ws.chat.update(cx, |c, _| c.fake_runs.push_back(rx)));
        ws.update_in(cx, |ws, window, cx| {
            ws.set_agent_text("SYNC TEST a long answer, please.", cx);
            ws.send_agent_message(window, cx);
        });
        cx.run_until_parked();
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::MessageStart)).unwrap();
        tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("It starts. ".repeat(40)))).unwrap();
        cx.run_until_parked();
        let mut chunk = 0.;
        let frames = glide(&ws, cx, 120., true, &mut |_, ms| {
            // A piece every 30 ms, a code block every 1.2 s.
            if ms >= chunk {
                tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("more words ".into()))).unwrap();
                if chunk > 0. && (chunk as u32).is_multiple_of(1200) {
                    tx.send_blocking(RunEvent::Claude(ClaudeEvent::Delta("\n\n```\ncode line\ncode line\n```\n\n".into()))).unwrap();
                }
                chunk += 30.;
            }
        });
        assert_even(&frames, 120., "the AI panel, streaming below");
        assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up: not following");
    }

    /// 4. The transcript sent to its end during the tail (a reply being
    /// followed) wins: it stays there, and the follower stops.
    #[gpui::test]
    fn the_end_during_the_tail_wins(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-jump");
        let (ws, cx) = open(cx);
        let mut sent = None;
        let w = ws.clone();
        let frames = glide(&ws, cx, 120., true, &mut |cx, ms| {
            if sent.is_none() && ms >= 900. {
                w.update(cx, |ws, cx| {
                    ws.agent_scroll.scroll_to_bottom();
                    cx.notify();
                });
                sent = Some(ms);
            }
        });
        let from = sent.expect("sent in the replay");
        let max = ws.read_with(cx, |ws, _| f32::from(ws.agent_scroll.max_offset().y));
        let after: Vec<f32> = frames.iter().filter(|f| f.ms > from).map(|f| f.top).collect();
        assert!(after.iter().all(|t| (t - max).abs() < 0.5), "at the end, and it stays there: {after:?}");
        assert!(!ws.read_with(cx, |ws, _| ws.agent_pace.running()), "the follower stopped");
    }

    /// A finger moving the transcript up, while a reply is followed, stops
    /// following it, as the transcript's own scroll did.
    #[gpui::test]
    fn a_swipe_up_stops_following(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-follow");
        let (ws, cx) = open(cx);
        ws.update(cx, |ws, cx| {
            ws.agent_follow = true;
            ws.agent_scroll.scroll_to_bottom();
            cx.notify();
        });
        cx.run_until_parked();
        crate::design::pace::set_on(true);
        let at = cx.debug_bounds("agent-scroll").expect("the transcript").center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        TEST_PHASES.set(Some((1, 0)));
        cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(12.))), modifiers: Modifiers::none(), touch_phase: TouchPhase::Started, ..Default::default() });
        TEST_PHASES.set(None);
        crate::design::pace::set_on(false);
        assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up to read: not following");
    }

    /// Settings opened over the panel: a glide over where both are moves
    /// Settings' page, never the transcript behind the card.
    #[gpui::test]
    fn a_glide_on_settings_over_the_panel_leaves_the_panel(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-under-settings");
        let (ws, cx) = open(cx);
        cx.simulate_resize(size(px(1100.), px(800.)));
        ws.update(cx, |ws, cx| {
            ws.agent_follow = false;
            ws.agent_scroll.set_offset(point(px(0.), px(-1000.)));
            cx.notify();
        });
        ws.update_in(cx, |ws, window, cx| crate::settings_overlay::open_settings(ws, Some(crate::settings_overlay::Section::Shortcuts), window, cx));
        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        let (panel, page) = (cx.debug_bounds("agent-scroll").expect("the transcript"), cx.debug_bounds("settings-pane").expect("Settings' page"));
        let both = panel.intersect(&page);
        assert!(both.size.width > px(20.) && both.size.height > px(20.), "Settings' page over the transcript: {panel:?} {page:?}");
        let panel_top = top_of(&ws);
        let before = panel_top(cx);
        let page_top = {
            let ws = ws.clone();
            move |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| -f32::from(crate::settings_overlay::scroll_of(&ws.settings).offset().y))
        };
        for paced in [true, false] {
            // Each round from the page's top.
            ws.update(cx, |ws, cx| {
                crate::settings_overlay::scroll_of(&ws.settings).set_offset(point(px(0.), px(0.)));
                cx.notify();
            });
            cx.run_until_parked();
            assert_eq!(page_top(cx), 0., "switch {paced}: from the top");
            let frames = replay(cx, both.center(), 120., paced, &page_top, &mut |_, _| {});
            assert!(frames.last().unwrap().top > 1000., "switch {paced}: Settings' page moved ({})", frames.last().unwrap().top);
            assert_eq!(panel_top(cx), before, "switch {paced}: the transcript behind the card stays");
            assert!(!ws.read_with(cx, |ws, _| ws.agent_pace.running()), "switch {paced}: the panel's follower took nothing");
        }
    }

    /// Sent during a glide up: the rest of that glide is dropped, and it
    /// doesn't stop following the reply again.
    #[gpui::test]
    fn the_rest_of_a_glide_after_sending_leaves_following_on(cx: &mut TestAppContext) {
        let _dir = crate::persistence::TestDir::new("paced-panel-sent-mid-glide");
        let (ws, cx) = open(cx);
        crate::design::pace::set_on(true);
        let at = cx.debug_bounds("agent-scroll").expect("the transcript").center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        let wheel = |cx: &mut VisualTestContext, dy: f32, ph: usize, mo: usize| {
            cx.executor().advance_clock(Duration::from_millis(8));
            TEST_PHASES.set(Some((ph, mo)));
            cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), modifiers: Modifiers::none(), touch_phase: TouchPhase::Moved, ..Default::default() });
            TEST_PHASES.set(None);
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
            });
            cx.run_until_parked();
        };
        // Fingers up, lift, the glide going on up.
        for _ in 0..3 {
            wheel(cx, 12., 4, 0);
        }
        wheel(cx, 0., 8, 0);
        wheel(cx, 10., 0, 1);
        wheel(cx, 8., 0, 4);
        assert!(!ws.read_with(cx, |ws, _| ws.agent_follow), "scrolled up: not following");
        // Sent: the reply is followed from here.
        ws.update(cx, |ws, cx| ws.follow_the_reply(cx));
        for dy in [6., 4., 3., 2.] {
            wheel(cx, dy, 0, 4);
        }
        crate::design::pace::set_on(false);
        assert!(ws.read_with(cx, |ws, _| ws.agent_follow), "the rest of the old glide didn't stop following");
    }
}
