//! Paced scrolling, on a glide recorded from his trackpad (`pace_glide.rs`).

use super::glide::GLIDE;
use super::{Input, Pacer};
use std::time::{Duration, Instant};

/// A 120 Hz screen's frame.
const TICK: f32 = 1000. / 120.;
const MAX: f32 = 100_000.;
/// A device pixel on a 2× screen, in points.
const DP: f32 = 0.5;

fn at(base: Instant, ms: f32) -> Instant {
    base + Duration::from_secs_f32(ms / 1000.)
}

fn input(ph: u8, mo: u8) -> Input {
    Input::from_phases(ph as usize, mo as usize)
}

/// Where the note is at each frame of a 120 Hz screen, paced: the events
/// up to that frame (none after `cut`) given to the pacer, then the frame.
fn paced(until: f32, cut: f32, mut each: impl FnMut(&mut Pacer, f32, &mut f32)) -> Vec<f32> {
    let base = Instant::now();
    let mut p = Pacer::default();
    let (mut top, mut next, mut out) = (0f32, 0usize, Vec::new());
    let mut tick = 0.;
    while tick <= until {
        while next < GLIDE.len() && GLIDE[next].0 <= tick && GLIDE[next].0 <= cut {
            let (t, dy, ph, mo) = GLIDE[next];
            assert!(p.wheel(at(base, t), dy, input(ph, mo), top, MAX), "a trackpad's event is taken");
            next += 1;
        }
        if let (Some(y), _) = p.frame(at(base, tick), top, MAX, DP) {
            top = y;
        }
        each(&mut p, tick, &mut top);
        out.push(top);
        tick += TICK;
    }
    out
}

/// As before: the note at each frame is where the events so far put it.
fn old(until: f32) -> Vec<f32> {
    let (mut top, mut next, mut out) = (0f32, 0usize, Vec::new());
    let mut tick = 0.;
    while tick <= until {
        while next < GLIDE.len() && GLIDE[next].0 <= tick {
            top -= GLIDE[next].1;
            next += 1;
        }
        out.push(top);
        tick += TICK;
    }
    out
}

/// In the glide's last `ms` while the note still moves: how often one
/// frame's step differs from the one before by more than half (a frame
/// that stands still between moving ones counts). Even motion: none.
fn uneven(tops: &[f32], ms: f32) -> (usize, usize) {
    let moving = tops.windows(2).rposition(|w| (w[1] - w[0]).abs() > 1e-3).map_or(0, |i| i + 1);
    let from = moving.saturating_sub((ms / TICK) as usize);
    let steps: Vec<f32> = tops[from..=moving].windows(2).map(|w| w[1] - w[0]).collect();
    let jumps = steps.windows(2).filter(|w| { let (a, b) = (w[0].abs(), w[1].abs()); a.max(b) > 0. && (a - b).abs() / a.max(b) > 0.5 }).count();
    (jumps, steps.len())
}

fn end() -> f32 {
    GLIDE.last().unwrap().0 + 100.
}

#[test]
fn no_frames_are_asked_for_at_rest() {
    let base = Instant::now();
    let mut p = Pacer::default();
    assert_eq!(p.frame(base, 0., MAX, DP), (None, false), "nothing yet: no frame");
    let mut top = 0.;
    let mut more_at_end = true;
    for &(t, dy, ph, mo) in GLIDE {
        p.wheel(at(base, t), dy, input(ph, mo), top, MAX);
        if let (Some(y), _) = p.frame(at(base, t), top, MAX, DP) {
            top = y;
        }
    }
    // Past the last event and the lag: the last point, and no more frames.
    for k in 1..20 {
        let (y, more) = p.frame(at(base, end() + k as f32 * TICK), top, MAX, DP);
        if let Some(y) = y {
            top = y;
        }
        more_at_end = more;
    }
    assert!(!more_at_end && !p.running(), "at rest: no frames");
}

#[test]
fn a_finger_touching_during_a_glide_stops_it_at_once() {
    // A touch 300 ms into the glide.
    let lift = GLIDE.iter().find(|e| e.3 == 1).unwrap().0;
    let touch = lift + 300.;
    let mut touched_at = None;
    // macOS sends no more of the glide once a finger lands.
    let tops = paced(end(), touch, |p, tick, top| {
        if touched_at.is_none() && tick >= touch {
            p.wheel(Instant::now(), 0., Input::Finger, *top, MAX);
            touched_at = Some(*top);
        }
    });
    let held = touched_at.unwrap();
    let after = (touch / TICK) as usize + 1;
    assert!(tops[after..].iter().all(|&t| (t - held).abs() < 0.01), "it stays where the finger caught it");
}

#[test]
fn something_else_moving_the_note_during_a_glide_wins() {
    let lift = GLIDE.iter().find(|e| e.3 == 1).unwrap().0;
    let jump = lift + 300.;
    let mut jumped = None;
    let tops = paced(end(), f32::MAX, |_, tick, top| {
        if jumped.is_none() && tick >= jump {
            // A Vim key or a link: the note 2,000 points further.
            *top += 2000.;
            jumped = Some(*top);
        }
    });
    let to = jumped.unwrap();
    let after = (jump / TICK) as usize + 1;
    assert!(tops[after..].iter().all(|&t| (t - to).abs() < 0.01), "the jump stays; the rest of the glide is dropped");
}

#[test]
fn fingers_follow_one_to_one_and_the_lift_off_drops_nothing() {
    let base = Instant::now();
    let mut p = Pacer::default();
    // GPUI's list would lose the -32 here: the lift-off's 0 in the same frame.
    for (i, dy) in [-10., -32., 0.].into_iter().enumerate() {
        let input = if i == 2 { Input::from_phases(8, 0) } else { Input::Finger };
        assert!(p.wheel(at(base, i as f32), dy, input, 0., MAX));
    }
    assert_eq!(p.frame(at(base, 3.), 0., MAX, DP).0, Some(42.), "every point, at once");
}

#[test]
fn a_mouse_wheel_is_left_to_the_list() {
    let mut p = Pacer::default();
    assert!(!p.wheel(Instant::now(), -40., Input::from_phases(0, 0), 0., MAX), "no phases: GPUI's own scrolling");
    assert!(!p.running());
}

#[test]
fn it_never_goes_past_the_ends() {
    let base = Instant::now();
    let mut p = Pacer::default();
    p.wheel(base, 500., Input::Finger, 100., 300.);
    assert_eq!(p.frame(base, 100., 300., DP).0, Some(0.), "the top");
    p.wheel(base, -5000., Input::Finger, 0., 300.);
    assert_eq!(p.frame(base, 0., 300., DP).0, Some(300.), "the end");
}

/// On by default now that the fast part is today's path exactly
/// (`docs/tasks/scroll-tail.md`): nothing saved is on; the old pacer's
/// "0" doesn't turn it off (that was about the crawl); its own "0" does.
#[test]
fn paced_scrolling_is_on_unless_it_was_turned_off() {
    assert!(super::saved_on(None), "nothing saved: on");
    assert!(!super::saved_on(Some("0")), "turned off: stays off");
    assert!(super::saved_on(Some("1")), "turned on: on");
    assert!(crate::settings::Settings::default().paced_scroll, "Settings › Editor shows it on");
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
    assert!(crate::settings::Settings::load_in(&conn).paced_scroll, "a library that never set it: on");
    conn.execute("INSERT INTO meta(key, value) VALUES (?, '0')", [super::OLD_KEY]).unwrap();
    assert!(crate::settings::Settings::load_in(&conn).paced_scroll, "the old pacer's \"0\" only: on");
    conn.execute("INSERT INTO meta(key, value) VALUES (?, '0')", [super::KEY]).unwrap();
    assert!(!crate::settings::Settings::load_in(&conn).paced_scroll, "its own \"0\": off");
    let old: String = conn.query_row("SELECT value FROM meta WHERE key = ?", [super::OLD_KEY], |r| r.get(0)).unwrap();
    assert_eq!(old, "0", "the old row is left as it was");
}

#[path = "pace_tail_tests.rs"]
pub(crate) mod tail;
