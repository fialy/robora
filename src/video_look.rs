//! The look of the video window's strip (the owner's choice, "Lively"):
//! raised buttons that sink when pressed, what sounds filled with the
//! accent, and a strip that turns red while recording. Only this window
//! moves like this (`design::motion`); under Reduce Motion nothing in it
//! does, and colours change at once. Nothing here is over the player.

use crate::design::{alpha, color, icon, mix, motion, shape, text};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A button's face, and its place: room above to rise, and its edge below.
const FACE: f32 = 30.;
const RISE: f32 = 1.;
const EDGE: f32 = 2.;
pub(crate) const BUTTON_H: f32 = RISE + FACE + EDGE;
const RADIUS: f32 = 8.;
/// Record and Stop, at least.
const RECORD_W: f32 = 106.;
const MARK: f32 = 12.;
/// How long a button, and the strip, take to change.
const TURN: Duration = Duration::from_millis(140);
const STRIP_TURN: Duration = Duration::from_millis(300);
/// A new number: up from below, a little over, and back.
const LAND: Duration = Duration::from_millis(450);
const FROM_BELOW: f32 = 18.;
/// The number being recorded, once.
const PULSE: Duration = Duration::from_millis(1600);
/// The ring round Stop: silent, loud, and when it can't tell.
const RING: (f32, f32) = (3., 9.);
const RING_STILL: f32 = 5.;

/// What a button is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    /// What it does sounds now.
    On,
    /// Stop.
    Red,
}

/// The mark before a button's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    None,
    Icon(&'static str),
    Dot,
    Square,
    Bars,
}

/// How a button is drawn: all opaque, so its edge never shows through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub fill: Hsla,
    pub border: Hsla,
    pub edge: Hsla,
    pub text: Hsla,
    pub mark: Hsla,
    /// How far down it stands, and how much of its edge shows. Together
    /// always `EDGE`: its foot stays where it is.
    pub down: f32,
    pub lip: f32,
}

/// `c`, maybe see-through, as it looks on `ground`.
fn on(ground: Hsla, c: Hsla) -> Hsla {
    mix(ground, Hsla { a: 1., ..c }, c.a)
}

/// A light wash of the accent: a number under the mouse, a pressed button.
pub(crate) fn wash() -> Hsla {
    mix(color::background(), color::primary(), 0.14)
}

/// The strip: its line on top and its ground.
pub(crate) fn strip(recording: bool) -> (Hsla, Hsla) {
    let (c, t) = if recording { (color::destructive(), 0.08) } else { (color::primary(), 0.03) };
    (c, mix(color::background(), c, t))
}

/// `still`: Reduce Motion, it stands where it is.
pub(crate) fn look(tone: Tone, enabled: bool, hover: bool, press: bool, still: bool) -> Look {
    let page = color::background();
    let line = on(page, color::border());
    let (hover, press) = (hover && enabled, press && enabled);
    let down = match tone {
        _ if still => 0.,
        _ if press => EDGE,
        Tone::On => 1.,
        _ if hover => -RISE,
        _ => 0.,
    };
    let filled = |fill: Hsla, text: Hsla| {
        let edge = mix(fill, black(), 0.3);
        Look { fill: if hover { mix(fill, black(), 0.06) } else { fill }, border: edge, edge, text, mark: text, down, lip: EDGE - down }
    };
    let l = match tone {
        Tone::On => filled(color::button_primary(), color::button_primary_foreground()),
        Tone::Red => filled(color::delete_fill(), color::delete_fill_foreground()),
        Tone::Plain => {
            let rest = mix(page, on(page, color::muted()), 0.6);
            let border = if hover || press { mix(line, color::primary(), 0.4) } else { line };
            Look {
                fill: if press { wash() } else if hover { mix(page, color::primary(), 0.04) } else { rest },
                border,
                edge: mix(border, color::foreground(), 0.18),
                text: color::foreground(),
                mark: if hover || press { color::primary() } else { color::foreground() },
                down,
                lip: EDGE - down,
            }
        }
    };
    if enabled {
        return l;
    }
    let faint = |c| mix(page, c, 0.4);
    Look { fill: faint(l.fill), border: faint(l.border), edge: faint(l.edge), text: faint(l.text), mark: faint(l.mark), ..l }
}

/// What can be partway from one to another.
pub(crate) trait Between: Copy + PartialEq {
    fn between(a: Self, b: Self, t: f32) -> Self;
}

impl Between for Look {
    fn between(a: Self, b: Self, t: f32) -> Self {
        let f = |a: f32, b: f32| a + (b - a) * t;
        Self {
            fill: mix(a.fill, b.fill, t),
            border: mix(a.border, b.border, t),
            edge: mix(a.edge, b.edge, t),
            text: mix(a.text, b.text, t),
            mark: mix(a.mark, b.mark, t),
            down: f(a.down, b.down),
            lip: f(a.lip, b.lip),
        }
    }
}

impl Between for (Hsla, Hsla) {
    fn between(a: Self, b: Self, t: f32) -> Self {
        (mix(a.0, b.0, t), mix(a.1, b.1, t))
    }
}

/// On its way from what it was to what it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn<T> {
    from: T,
    to: T,
    since: Instant,
}

impl<T: Between> Turn<T> {
    /// What's drawn at `now` for `to`, and whether it's still on its way.
    fn at(turn: &mut Option<Self>, to: T, over: Duration, now: Instant, still: bool) -> (T, bool) {
        let Some(t) = turn.as_mut().filter(|_| !still) else {
            *turn = Some(Self { from: to, to, since: now });
            return (to, false);
        };
        if t.to != to {
            *t = Self { from: t.drawn(over, now), to, since: now };
        }
        (t.drawn(over, now), t.from != t.to && now.saturating_duration_since(t.since) < over)
    }

    fn drawn(&self, over: Duration, now: Instant) -> T {
        let t = now.saturating_duration_since(self.since).as_secs_f32() / over.as_secs_f32();
        if t >= 1. || self.from == self.to { self.to } else { T::between(self.from, self.to, motion::ease_out(t)) }
    }
}

#[derive(Default)]
struct Held {
    hover: bool,
    press: bool,
    turn: Option<Turn<Look>>,
}

/// What moves in the strip, by the buttons' ids.
#[derive(Default)]
pub(crate) struct Moves {
    buttons: HashMap<&'static str, Held>,
    strip: Option<Turn<(Hsla, Hsla)>>,
    /// The number that was just recorded lands.
    landed: Option<(u64, Instant)>,
    /// Something still moves: another frame is wanted.
    pub going: bool,
}

impl Moves {
    pub fn hover(&mut self, id: &'static str, on: bool) {
        self.buttons.entry(id).or_default().hover = on;
    }

    pub fn press(&mut self, id: &'static str, on: bool) {
        self.buttons.entry(id).or_default().press = on;
    }

    pub fn button(&mut self, id: &'static str, tone: Tone, enabled: bool, now: Instant) -> Look {
        let still = motion::reduced();
        let h = self.buttons.entry(id).or_default();
        let (l, going) = Turn::at(&mut h.turn, look(tone, enabled, h.hover, h.press, still), TURN, now, still);
        self.going |= going;
        l
    }

    pub fn strip(&mut self, recording: bool, now: Instant) -> (Hsla, Hsla) {
        let (c, going) = Turn::at(&mut self.strip, strip(recording), STRIP_TURN, now, motion::reduced());
        self.going |= going;
        c
    }

    pub fn land(&mut self, id: u64, now: Instant) {
        self.landed = Some((id, now));
    }

    /// How far below its place number `id` is now, and how solid.
    pub fn landing(&mut self, id: u64, now: Instant) -> (f32, f32) {
        let Some((_, since)) = self.landed.filter(|(l, _)| *l == id && !motion::reduced()) else { return (0., 1.) };
        let t = now.saturating_duration_since(since).as_secs_f32() / LAND.as_secs_f32();
        if t >= 1. {
            self.landed = None;
            return (0., 1.);
        }
        self.going = true;
        (FROM_BELOW * (1. - over_and_back(t)), (t * 2.).min(1.))
    }
}

/// Ease-out that goes a little past the end first.
fn over_and_back(t: f32) -> f32 {
    let (c, u) = (1.4, t - 1.);
    1. + (c + 1.) * u.powi(3) + c * u.powi(2)
}

/// How solid the number being recorded is, `since` it began.
pub(crate) fn pulse(since: Duration) -> f32 {
    if motion::reduced() {
        return 1.;
    }
    let t = since.as_secs_f32() / PULSE.as_secs_f32();
    0.9 + 0.1 * (t * std::f32::consts::TAU).cos()
}

/// The ring round Stop: `loud` from 0 to 1, if it's known.
pub(crate) fn ring(loud: Option<f32>) -> f32 {
    match loud.filter(|_| !motion::reduced()) {
        Some(l) => RING.0 + (RING.1 - RING.0) * l.clamp(0., 1.),
        None => RING_STILL,
    }
}

/// A microphone's level in dB, as loudness from 0 (a quiet room) to 1.
pub(crate) fn loudness(db: f32) -> f32 {
    if db.is_finite() { ((db + 50.) / 40.).clamp(0., 1.) } else { 0. }
}

/// A button's words. `widest`: the longest it ever has, whose room it
/// keeps, so its neighbours stay where they are.
#[derive(Clone, Copy)]
pub(crate) struct Words {
    pub label: &'static str,
    pub widest: &'static str,
    pub key: &'static str,
    pub mark: Mark,
}

/// A button as `l`, with a `ring` round it. The caller adds what it does;
/// its box, which takes the clicks, never moves.
pub(crate) fn button(id: &'static str, w: Words, l: Look, ring: Option<f32>, enabled: bool) -> Stateful<Div> {
    let red = if enabled { color::destructive() } else { l.mark };
    let mark = match w.mark {
        Mark::None => None,
        Mark::Icon(name) => Some(icon(name, MARK, l.mark).into_any_element()),
        Mark::Dot => Some(div().flex_none().size(px(MARK)).p(px(1.5)).child(div().size_full().rounded_full().bg(red)).into_any_element()),
        Mark::Square => Some(div().flex_none().size(px(MARK)).p(px(1.5)).child(div().size_full().rounded(px(2.)).bg(l.mark)).into_any_element()),
        Mark::Bars => Some(
            div()
                .flex()
                .flex_none()
                .size(px(MARK))
                .items_center()
                .justify_between()
                .children([5., 11., 7.].map(|h| div().w(px(2.5)).h(px(h)).rounded(px(1.)).bg(l.mark)))
                .into_any_element(),
        ),
    };
    let top = RISE + l.down;
    let behind = |c| div().absolute().bg(c);
    div()
        .id(id)
        .debug_selector(move || id.into())
        // No tooltips here (the owner, 2026-12-26): the words are on it.
        .aria_label(w.label)
        .relative()
        .flex_none()
        .h(px(BUTTON_H))
        .pt(px(top))
        .text_size(px(shape::ui_text()))
        .when(enabled, |d| d.cursor_pointer())
        .when_some(ring, |d, r| {
            d.child(behind(alpha(color::delete_fill(), 0.22)).left(px(-r)).right(px(-r)).top(px(top - r)).h(px(FACE + 2. * r)).rounded(px(RADIUS + r)))
        })
        .child(behind(l.edge).left_0().right_0().top(px(top + l.lip)).h(px(FACE)).rounded(px(RADIUS)))
        .child(
            div()
                .relative()
                .h(px(FACE))
                .when(id == "video-record", |d| d.min_w(px(RECORD_W)))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(l.border)
                .bg(l.fill)
                .text_color(l.text)
                .children(mark)
                .child(
                    div()
                        .relative()
                        .whitespace_nowrap()
                        .child(div().invisible().child(w.widest))
                        .child(div().absolute().top_0().left_0().right_0().text_center().child(w.label)),
                )
                .child(
                    div()
                        .px(px(5.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(mix(l.fill, l.text, 0.25))
                        .text_size(px(text::XS))
                        .text_color(mix(l.fill, l.text, 0.75))
                        .child(w.key),
                ),
        )
}

/// A number's box: filled while it's the chosen one, or being recorded.
pub(crate) fn numeral(n: u32, filled: Option<(Hsla, Hsla)>) -> Div {
    let (fill, tone) = filled.unwrap_or((transparent_black(), color::muted_foreground()));
    div()
        .relative()
        .flex_none()
        .min_w(px(26.))
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS))
        .bg(fill)
        .text_color(tone)
        .child(n.to_string())
}

#[cfg(test)]
#[path = "video_look_tests.rs"]
mod tests;
