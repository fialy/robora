//! Paced scrolling: the end of a trackpad glide, drawn evenly (owner on
//! 1000: "there is kinda shaking just a second before scrolling settle";
//! on 1110: "it is fast it just flikkers when i scroll long and let it
//! stop byt itself"). `docs/design/scroll-tail.md`, option A.
//!
//! macOS sends a glide's last ~100 points as 1- to 4-point steps at uneven
//! gaps (8, 17, 33, 33, 67 ms). Drawn as they arrive, the stop flickers.
//! While the glide is fast (a step over `FAST`) the note is drawn exactly
//! where the wheel put it, as without this: no crawl into blocks not
//! measured yet. In the tail, a follower moves the note at the glide's own
//! recent speed, in whole device pixels, never past the wheel's position
//! and never more than `LAG` of motion behind it, and stops exactly where
//! the wheel stops. Fingers on the trackpad follow 1:1, at once; a mouse
//! wheel is GPUI's own scrolling.
//!
//! While it paces, it takes the wheel's events from GPUI's list (which
//! also drops a frame's deltas when the lift-off's 0 comes with them: a
//! zero's `signum` is +1), so the note moves only where this puts it.
//! Anything else that moves the note during a glide (a Vim key, a link)
//! wins, and the glide stops. On unless "Smooth glide ends" in Settings ›
//! Appearance was turned off; Reduce Motion doesn't change it (it adds no
//! motion).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Where Settings › Appearance's "Smooth glide ends" is stored: "1" on, "0"
/// off. A key of its own (coordination, 2026-12-23): the old pacer's
/// `OLD_KEY` "0" was about its crawl, so it doesn't switch this off. That
/// row is left as it is and no longer read.
pub const KEY: &str = "scroll.tail";

/// The old pacer's key (20 ms behind, off by default), not read any more.
#[cfg(test)]
pub const OLD_KEY: &str = "scroll.paced";

#[cfg(not(test))]
static ON: AtomicBool = AtomicBool::new(false);

// Per test thread (each gpui test runs on one): a test's `app::init`
// mustn't turn it off under another test that turned it on.
#[cfg(test)]
thread_local! {
    static ON: AtomicBool = const { AtomicBool::new(false) };
}

/// On unless it was turned off: nothing saved is on; a "0" stays off.
pub fn saved_on(v: Option<&str>) -> bool {
    v != Some("0")
}

pub fn set_on(on: bool) {
    #[cfg(not(test))]
    ON.store(on, Ordering::Relaxed);
    #[cfg(test)]
    ON.with(|o| o.store(on, Ordering::Relaxed));
}

pub fn on() -> bool {
    #[cfg(not(test))]
    return ON.load(Ordering::Relaxed);
    #[cfg(test)]
    ON.with(|o| o.load(Ordering::Relaxed))
}

/// A glide step over this many points is drawn as it comes (the glide is
/// fast: today's path exactly); at or under it, the tail's follower.
pub const FAST: f32 = 4.;

/// The furthest the follower falls behind, in time of motion at the
/// glide's speed (about one long event gap): past it, it speeds up.
pub const LAG: Duration = Duration::from_millis(70);

/// How far behind the follower keeps, in time of motion: about one of the
/// tail's event gaps, so it doesn't catch up and wait for the next one.
pub const KEEP: Duration = Duration::from_millis(40);

/// How gently it's steered toward `KEEP`: a gap off by this much time of
/// motion changes its speed by the glide's whole speed. Long, so a 1-point
/// event changes the speed only a little.
const STEER: Duration = Duration::from_millis(100);

/// Once the glide has ended, the follower finishes at least this fast
/// (points a second): the tail's own slowest, so it never creeps.
const END_SPEED: f32 = 15.;

/// The glide's speed: over its last this many steps.
const SPEED_OVER: usize = 3;

/// A glide with no event for this long has ended (its end event lost).
const STALE: Duration = Duration::from_millis(150);

/// A move of the note this far from where it was put is someone else's.
const JUMP: f32 = 0.5;

/// What a wheel event is, from AppKit's phases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// Fingers on the trackpad (a phase, no momentum).
    Finger,
    /// The glide after the fingers lift; `last`: its end.
    Glide { last: bool },
    /// A mouse wheel, or no phases: GPUI's own scrolling.
    Other,
}

impl Input {
    /// From `NSEvent`'s `phase` and `momentumPhase` bits.
    pub fn from_phases(phase: usize, momentum: usize) -> Self {
        if momentum != 0 {
            Input::Glide { last: momentum & (8 | 16) != 0 }
        } else if phase != 0 {
            Input::Finger
        } else {
            Input::Other
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    #[default]
    Off,
    Finger,
    Glide,
}

#[derive(Default)]
pub struct Pacer {
    mode: Mode,
    /// Where the wheel has put the note: its own sum, clamped.
    target: f32,
    /// The glide's last steps: (when, dy as given).
    steps: VecDeque<(Instant, f32)>,
    /// In the tail: the follower's own position (not snapped), and the
    /// frame it was last moved at. Once set, the glide stays the tail's
    /// until it ends, also through a bigger step (macOS joins events).
    follow: Option<(f32, Instant)>,
    ended: bool,
    last_event: Option<Instant>,
    /// Where it last put the note.
    put: Option<f32>,
    /// Something else moved the note during this glide: the rest of the
    /// glide's events are taken and dropped (until a touch or a wheel).
    dropped: bool,
    /// Those stops so far (the scroll trace's; kept through `stop`).
    jumps: u32,
}

impl Pacer {
    /// A wheel event over the note, `dy` as GPUI gives it (down is
    /// negative), the note's top `top` of `max`. Whether it's taken (then
    /// the list mustn't scroll by it too).
    pub fn wheel(&mut self, now: Instant, dy: f32, input: Input, top: f32, max: f32) -> bool {
        match input {
            Input::Other => {
                self.mouse_wheel();
                false
            }
            Input::Finger => {
                // A touch, also one that stops a glide: from where the note is.
                self.dropped = false;
                if self.mode != Mode::Finger {
                    self.target = top;
                    self.steps.clear();
                    self.follow = None;
                    self.ended = false;
                }
                self.mode = Mode::Finger;
                self.target = (self.target - dy).clamp(0., max);
                self.last_event = Some(now);
                true
            }
            Input::Glide { .. } if self.dropped => true,
            Input::Glide { last } => {
                if self.mode == Mode::Off {
                    self.target = top;
                }
                self.mode = Mode::Glide;
                self.target = (self.target - dy).clamp(0., max);
                if dy != 0. {
                    self.steps.push_back((now, dy));
                    while self.steps.len() > SPEED_OVER + 1 {
                        self.steps.pop_front();
                    }
                }
                self.ended |= last;
                self.last_event = Some(now);
                true
            }
        }
    }

    /// Before a frame: where the note goes now, if this moves it, and
    /// whether to ask for the next frame (only while a glide runs: none at
    /// rest). `dp`: one device pixel, in points (0.5 on a 2× screen).
    pub fn frame(&mut self, now: Instant, top: f32, max: f32, dp: f32) -> (Option<f32>, bool) {
        if self.mode == Mode::Off {
            return (None, false);
        }
        if self.put.is_some_and(|p| (top - p).abs() > JUMP) {
            // Moved by something else: that wins, the glide is over.
            let gliding = self.mode == Mode::Glide;
            self.stop();
            self.jumps += 1;
            self.dropped = gliding;
            return (None, false);
        }
        let target = self.target.clamp(0., max);
        let want = match self.mode {
            Mode::Off => return (None, false),
            Mode::Finger => target,
            Mode::Glide => {
                let fast = self.follow.is_none() && self.steps.back().is_none_or(|&(_, dy)| dy.abs() > FAST);
                let y = if fast {
                    // Fast: where the wheel put it, as without this.
                    target
                } else {
                    self.tail(now, top, target, dp)
                };
                let stale = self.last_event.is_some_and(|t| now.duration_since(t) > STALE);
                if (y - target).abs() < 1e-4 && (self.ended || stale) {
                    // Exactly where the wheel stopped, then rest: no more
                    // frames asked for.
                    self.stop();
                    return (((top - target).abs() > 0.001).then_some(target), false);
                }
                y
            }
        };
        self.put = Some(want);
        (Some(want), self.mode == Mode::Glide)
    }

    /// Rows above where the note is read got their real heights (a
    /// picture's size came, a row was measured): what's on screen is where
    /// it was, `by` points further down the note. Everything the glide
    /// holds moves with it, so it goes on instead of being taken for moved
    /// by something else.
    pub fn rebase(&mut self, by: f32) {
        if self.mode == Mode::Off {
            return;
        }
        self.target += by;
        if let Some(p) = &mut self.put {
            *p += by;
        }
        if let Some((f, _)) = &mut self.follow {
            *f += by;
        }
    }

    /// Where it last put the note, while it moves it.
    pub fn put(&self) -> Option<f32> {
        self.put
    }

    /// The tail's follower at `now`: on from where the note is drawn, at
    /// the glide's recent speed, steered gently to stay about `KEEP`
    /// behind (and faster past `LAG`), never past `target`; drawn at whole
    /// device pixels, the rest carried. Once the glide has ended, it
    /// finishes at that speed.
    fn tail(&mut self, now: Instant, top: f32, target: f32, dp: f32) -> f32 {
        let (f, then) = self.follow.unwrap_or((top, now));
        let gap = target - f;
        let dt = now.saturating_duration_since(then).min(Duration::from_millis(50)).as_secs_f32();
        let v = self.speed();
        let steer = if self.ended { 0. } else { (gap.abs() - v * KEEP.as_secs_f32()) / STEER.as_secs_f32() };
        let mut speed = (v + steer).max(v * 0.5).max(gap.abs() / LAG.as_secs_f32());
        if self.ended {
            speed = speed.max(END_SPEED);
        }
        // Within a quarter of a device pixel: exactly there (the design's
        // rule), so it rests and asks for no more frames.
        let f = if gap.abs() <= (speed * dt).max(dp / 4.) { target } else { f + gap.signum() * speed * dt };
        self.follow = Some((f, now));
        if f == target {
            return target;
        }
        // Whole device pixels toward the target, from where it was drawn:
        // never past `f`, so never past the target.
        let moved = ((f - top).abs() / dp).floor() * dp;
        top + (f - top).signum() * moved
    }

    /// The glide's speed in points a second: its last steps over their time.
    fn speed(&self) -> f32 {
        let n = self.steps.len();
        if n < 2 {
            return 0.;
        }
        let span = self.steps[n - 1].0.duration_since(self.steps[0].0).as_secs_f32();
        let dist: f32 = self.steps.iter().skip(1).map(|&(_, dy)| dy.abs()).sum();
        if span > 0. { dist / span } else { 0. }
    }

    /// A mouse wheel (lines, or no phases): the list's own. During a glide
    /// it wins as a jump does, and the rest of the glide is dropped.
    pub fn mouse_wheel(&mut self) {
        let gliding = self.mode == Mode::Glide;
        self.stop();
        self.dropped = gliding;
    }

    /// Something else took over (a key, a press, the setting).
    pub fn stop(&mut self) {
        *self = Pacer { jumps: self.jumps, ..Pacer::default() };
    }

    /// For the scroll trace: its mode (0 off, 1 fingers, 2 glide), target,
    /// where it last put the note, its stops so far, and whether it's
    /// dropping a glide.
    pub(crate) fn trace(&self) -> (u8, f32, f32, u32, bool) {
        let mode = match self.mode {
            Mode::Off => 0,
            Mode::Finger => 1,
            Mode::Glide => 2,
        };
        (mode, self.target, self.put.unwrap_or(f32::NAN), self.jumps, self.dropped)
    }

    /// Dropping the rest of a glide something else took over from.
    pub fn dropping(&self) -> bool {
        self.dropped
    }

    pub fn running(&self) -> bool {
        self.mode != Mode::Off
    }
}

/// The phases of the event being handled (AppKit's `currentEvent`; GPUI's
/// scroll event doesn't carry the momentum phase).
#[cfg(target_os = "macos")]
pub fn phases() -> (usize, usize) {
    #[cfg(test)]
    if let Some(p) = TEST_PHASES.get() {
        return p;
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else { return (0, 0) };
    match objc2_app_kit::NSApplication::sharedApplication(mtm).currentEvent() {
        Some(e) => (e.phase().0, e.momentumPhase().0),
        None => (0, 0),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn phases() -> (usize, usize) {
    #[cfg(test)]
    if let Some(p) = TEST_PHASES.get() {
        return p;
    }
    (0, 0)
}

#[cfg(test)]
thread_local! {
    /// The phases a test's next wheel events have.
    pub(crate) static TEST_PHASES: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[path = "pace_glide.rs"]
pub(crate) mod glide;

#[cfg(test)]
#[path = "pace_tests.rs"]
pub(crate) mod tests;
