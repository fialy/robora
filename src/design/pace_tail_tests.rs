//! The tail's follower on his recorded glide (`docs/tasks/scroll-tail.md`,
//! tests 1–5): replayed at its own times, drawn at 120 Hz and at 60 Hz.

use super::super::glide::GLIDE;
use super::super::{FAST, Input, LAG, Pacer};
use super::{DP, MAX, at, input};
use std::time::Instant;

/// One drawn frame: when (ms), where the note is drawn, where the wheel
/// has put it (the raw path), and whether the glide is still fast there
/// (fingers, or its last step over `FAST`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub ms: f32,
    pub top: f32,
    pub raw: f32,
    pub fast: bool,
}

/// The glide's events up to each frame, then the frame; with the pacer
/// (`paced`) or as without it (the note where the events put it).
fn replay(hz: f32, paced: bool) -> Vec<Frame> {
    replay_of(GLIDE, hz, paced)
}

fn replay_of(glide: &[(f32, f32, u8, u8)], hz: f32, paced: bool) -> Vec<Frame> {
    let tick = 1000. / hz;
    let base = Instant::now();
    let mut p = Pacer::default();
    let (mut top, mut raw, mut next, mut fast, mut out) = (0f32, 0f32, 0usize, true, Vec::new());
    let mut ms = 0.;
    while ms <= glide.last().unwrap().0 + 400. {
        while next < glide.len() && glide[next].0 <= ms {
            let (t, dy, ph, mo) = glide[next];
            raw -= dy;
            if mo != 0 && dy != 0. {
                fast = dy.abs() > FAST;
            }
            if paced {
                assert!(p.wheel(at(base, t), dy, input(ph, mo), top, MAX), "a trackpad's event is taken");
            } else {
                top = raw;
            }
            next += 1;
        }
        if paced && let (Some(y), _) = p.frame(at(base, ms), top, MAX, DP) {
            top = y;
        }
        out.push(Frame { ms, top, raw, fast });
        ms += tick;
    }
    out
}

/// The frames from the first tail frame to the last move.
pub(crate) fn tail(frames: &[Frame]) -> &[Frame] {
    let from = frames.iter().position(|f| !f.fast).expect("a tail");
    let to = frames.windows(2).rposition(|w| w[1].top != w[0].top).map_or(from, |i| i + 1);
    &frames[from..=to]
}

/// Over the frames: how many of the last `n` steps stand still, and the
/// longest still run among them.
pub(crate) fn still(frames: &[Frame], n: usize) -> (usize, usize) {
    let steps: Vec<f32> = frames.windows(2).map(|w| w[1].top - w[0].top).collect();
    let last = &steps[steps.len().saturating_sub(n)..];
    let (mut count, mut run, mut longest) = (0, 0, 0);
    for &s in last {
        if s == 0. {
            count += 1;
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    (count, longest)
}

/// Uneven places in the tail: a move whose size differs from the one
/// before by more than one device pixel or 20% of it (a glide slowing
/// evenly at 60 Hz loses up to 17% a frame; raw's steps lose 25–50%), or
/// a gap between moves that
/// differs from the one before by more than one frame. And whether the
/// slow end (moves under 1 dp a frame) moves one device pixel at a time.
pub(crate) fn uneven(frames: &[Frame]) -> (usize, bool) {
    let t = tail(frames);
    let moves: Vec<(usize, f32)> = t.windows(2).enumerate().filter(|(_, w)| w[1].top != w[0].top).map(|(i, w)| (i, w[1].top - w[0].top)).collect();
    let mut bad = 0;
    for w in moves.windows(3) {
        let (g1, g2) = (w[1].0 - w[0].0, w[2].0 - w[1].0);
        if (w[2].1 - w[1].1).abs() > (DP + 1e-4).max(0.2 * w[1].1.abs()) || g1.abs_diff(g2) > 1 {
            bad += 1;
        }
    }
    // Where moves come a frame or more apart, each is one device pixel.
    let single = moves.windows(2).filter(|w| w[1].0 - w[0].0 > 1).all(|w| (w[1].1 - DP).abs() < 1e-4);
    (bad, single)
}

fn report(hz: f32) -> String {
    let (p, r) = (replay(hz, true), replay(hz, false));
    let n = (hz * 0.6) as usize; // the last 73 frames at 120 Hz
    let ((ps, pl), (rs, rl)) = (still(tail(&p), n), still(tail(&r), n));
    let ((pb, psingle), (rb, _)) = (uneven(&p), uneven(&r));
    format!("{hz} Hz: still {ps} of the last {n} (raw {rs}), longest still run {pl} (raw {rl}); uneven {pb} (raw {rb}); single dp at the slow end: {psingle}")
}

/// 1. While the glide is fast, the note is drawn exactly where the wheel
/// put it: today's path (the no-crawl rule).
#[test]
fn while_fast_it_is_the_raw_path_exactly() {
    for hz in [120., 60.] {
        let p = replay(hz, true);
        let fast: Vec<_> = p.iter().take_while(|f| f.fast).collect();
        assert!(fast.len() > 20, "{hz} Hz: the fast part is replayed ({} frames)", fast.len());
        for f in fast {
            assert_eq!(f.top, f.raw, "{hz} Hz at {} ms", f.ms);
        }
    }
}

/// 2. Never backwards, never past where the wheel put it.
#[test]
fn never_backwards_never_ahead() {
    for hz in [120., 60.] {
        let p = replay(hz, true);
        for w in p.windows(2) {
            assert!(w[1].top >= w[0].top, "{hz} Hz: backwards at {} ms", w[1].ms);
        }
        for f in &p {
            assert!(f.top <= f.raw + 1e-4, "{hz} Hz: ahead at {} ms ({} > {})", f.ms, f.top, f.raw);
        }
    }
}

/// 3. It ends exactly at the wheel's sum, and nothing moves after.
#[test]
fn it_ends_at_the_wheels_sum_and_rests() {
    let sum: f32 = -GLIDE.iter().map(|e| e.1).sum::<f32>();
    for hz in [120., 60.] {
        let p = replay(hz, true);
        let at_end = p.iter().position(|f| f.top == sum).unwrap_or_else(|| panic!("{hz} Hz: never reaches {sum}"));
        assert!(p[at_end..].iter().all(|f| f.top == sum), "{hz} Hz: nothing after");
    }
}

/// 4. The tail moves evenly: move sizes within a device pixel of the one
/// before, gaps between moves within a frame, single device pixels at the
/// slow end. As drawn without it, the events' rhythm shows.
#[test]
fn the_tail_moves_evenly() {
    for hz in [120., 60.] {
        eprintln!("{}", report(hz));
        let (bad, single) = uneven(&replay(hz, true));
        let (raw_bad, _) = uneven(&replay(hz, false));
        assert_eq!(bad, 0, "{hz} Hz: paced, even");
        assert!(single, "{hz} Hz: one device pixel a move at the slow end");
        assert!(raw_bad > 5, "{hz} Hz: raw is uneven ({raw_bad}): this test tells them apart");
    }
}

/// When the glide's motion got to `y`: its events joined by straight
/// lines (each event's step spread over the time since the one before).
fn motion_at(y: f32) -> f32 {
    let (mut t0, mut y0) = (0f32, 0f32);
    for &(t, dy, _, _) in GLIDE {
        let y1 = y0 - dy;
        if y1 >= y && dy != 0. {
            return t0 + (t - t0) * ((y - y0) / (y1 - y0)).clamp(0., 1.);
        }
        if dy != 0. {
            (t0, y0) = (t, y1);
        }
    }
    t0
}

/// 5. Never more than about `LAG` of motion behind, and the end at most
/// about `LAG` after the raw path's.
#[test]
fn the_lag_is_bounded_and_the_end_comes_soon_after() {
    let lag = LAG.as_secs_f32() * 1000.;
    for hz in [120., 60.] {
        let tick = 1000. / hz;
        let (p, r) = (replay(hz, true), replay(hz, false));
        let mut worst = 0f32;
        let last_move = p.windows(2).rposition(|w| w[1].top != w[0].top).map_or(0, |i| i + 1);
        for f in &p[..=last_move] {
            worst = worst.max(f.ms - motion_at(f.top));
        }
        let end = |fr: &[Frame]| fr.windows(2).rposition(|w| w[1].top != w[0].top).map_or(0., |i| fr[i + 1].ms);
        let (pe, re) = (end(&p), end(&r));
        eprintln!("{hz} Hz: worst lag {worst:.0} ms; ends at {pe:.0} ms, raw {re:.0} ms");
        assert!(worst <= lag + tick, "{hz} Hz: lag {worst:.0} ms");
        assert!(pe - re <= lag + tick, "{hz} Hz: ends {:.0} ms after raw", pe - re);
    }
}

/// Fingers during the tail stop the follower at once, where the note is.
#[test]
fn a_finger_in_the_tail_stops_it_where_it_is() {
    let base = Instant::now();
    let mut p = Pacer::default();
    let mut top = 0.;
    let mut ms = 0.;
    let mut next = 0;
    while ms < 900. {
        while next < GLIDE.len() && GLIDE[next].0 <= ms {
            let (t, dy, ph, mo) = GLIDE[next];
            p.wheel(at(base, t), dy, input(ph, mo), top, MAX);
            next += 1;
        }
        if let (Some(y), _) = p.frame(at(base, ms), top, MAX, DP) {
            top = y;
        }
        ms += 1000. / 120.;
    }
    let held = top;
    p.wheel(at(base, ms), 0., Input::Finger, top, MAX);
    assert_eq!(p.frame(at(base, ms + 8.), top, MAX, DP).0, Some(held), "where the finger caught it");
}


/// One bigger step in the tail (macOS can join two events into one): the
/// follower stays the tail's, and no frame jumps. Each move is at most a
/// device pixel or 20% more than the one before.
#[test]
fn a_bigger_step_in_the_tail_doesnt_snap() {
    // Two 3-point events joined: the later one carries both steps.
    let mut glide = GLIDE.to_vec();
    let i = glide.iter().position(|e| e.0 > 780. && e.3 == 4).unwrap();
    assert_eq!((glide[i].1, glide[i + 1].1), (-3., -3.));
    glide[i + 1].1 = -6.;
    glide.remove(i);
    for hz in [120., 60.] {
        let p = replay_of(&glide, hz, true);
        let from = p.iter().position(|f| !f.fast).unwrap();
        let moves: Vec<f32> = p[from..].windows(2).map(|w| w[1].top - w[0].top).filter(|&m| m != 0.).collect();
        for (k, w) in moves.windows(2).enumerate() {
            assert!(w[1] <= w[0] + DP.max(0.2 * w[0]) + 1e-4, "{hz} Hz: move {k} jumps from {} to {}", w[0], w[1]);
        }
        assert_eq!(p.last().unwrap().top, p.last().unwrap().raw, "{hz} Hz: still ends at the sum");
    }
}

/// A slow flick: one small momentum step, then its end. It arrives exactly
/// at the wheel's position in a few frames, and then asks for no more.
/// With the speed small but not zero (two steps far apart), the same.
#[test]
fn a_flick_with_one_small_step_arrives_and_rests() {
    for glide in [
        vec![(0., -1., 1u8, 0u8), (10., -2., 4, 0), (20., 0., 8, 0), (30., -2., 0, 1), (40., 0., 0, 8)],
        vec![(0., -1., 1u8, 0u8), (10., -2., 4, 0), (20., 0., 8, 0), (30., -1., 0, 1), (900., -1., 0, 4), (910., 0., 0, 8)],
    ] {
        let base = Instant::now();
        let mut p = Pacer::default();
        let (mut top, mut next, mut ms) = (0f32, 0usize, 0f32);
        let sum: f32 = -glide.iter().map(|e: &(f32, f32, u8, u8)| e.1).sum::<f32>();
        let last = glide.last().unwrap().0;
        let mut rested_at = None;
        while ms < last + 1000. {
            while next < glide.len() && glide[next].0 <= ms {
                let (t, dy, ph, mo) = glide[next];
                p.wheel(at(base, t), dy, input(ph, mo), top, MAX);
                next += 1;
            }
            let (y, more) = p.frame(at(base, ms), top, MAX, DP);
            if let Some(y) = y {
                top = y;
            }
            if next == glide.len() && !more && rested_at.is_none() {
                rested_at = Some(ms);
            }
            if rested_at.is_some() {
                assert!(!more, "no frames asked for after it rests (at {ms} ms)");
            }
            ms += 1000. / 120.;
        }
        let rested = rested_at.expect("it rests");
        assert_eq!(top, sum, "exactly where the wheel put it");
        assert!(rested - last <= 200., "within 200 ms of the end ({} ms)", rested - last);
        assert!(!p.running());
    }
}

/// Rows above the place being read get their real heights mid-glide (a
/// picture's size came): the list is at the same place, its top 300 pt
/// further down the note. The pacer carries everything by that much and
/// the glide goes on exactly as before; without being told, it takes the
/// list for moved by something else and stops.
#[test]
fn rows_above_growing_mid_glide_carry_the_glide() {
    const GROW: f32 = 300.;
    let plain = replay(120., true);
    let at_frame = plain.iter().position(|f| !f.fast).unwrap() + 10;
    for told in [true, false] {
        let base = Instant::now();
        let mut p = Pacer::default();
        let (mut top, mut next, mut ms, mut i) = (0f32, 0usize, 0f32, 0usize);
        let mut out = Vec::new();
        while ms <= GLIDE.last().unwrap().0 + 400. {
            while next < GLIDE.len() && GLIDE[next].0 <= ms {
                let (t, dy, ph, mo) = GLIDE[next];
                p.wheel(at(base, t), dy, input(ph, mo), top, MAX + GROW);
                next += 1;
            }
            if i == at_frame {
                top += GROW;
                if told {
                    p.rebase(GROW);
                }
            }
            if let (Some(y), _) = p.frame(at(base, ms), top, MAX + GROW, DP) {
                top = y;
            }
            out.push(top);
            ms += 1000. / 120.;
            i += 1;
        }
        let after: Vec<f32> = plain[at_frame..].iter().map(|f| f.top + GROW).collect();
        if told {
            assert_eq!(&out[at_frame..], &after[..], "the same glide, 300 pt further down");
            assert_eq!(p.trace().3, 0, "no stop");
        } else {
            assert_eq!(p.trace().3, 1, "untold, it takes it for an outside move");
        }
    }
}
