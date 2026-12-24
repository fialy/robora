//! The AI's working mark, from the app's icon (owner, 2026-12-21): rings
//! with an opening turn round its heart, each against the next. From Send
//! until the turn is over it's at the transcript's end, beside the state's
//! words, also under a reply being written; above the message field, and
//! smaller, only while that one can't be seen. Live's sign is the same.
//!
//! Every ring is a `TimedTransformation` on its own layer, so it moves in
//! the scene: the window is never rendered again for it. Under Reduce
//! Motion the mark is still, and its words stay.

use crate::agent_panel::Line;
use crate::chat::{Activity, Chat};
use crate::design::icons::icon;
use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, TimedTransformation,
    Transformation, div, prelude::FluentBuilder, px,
};
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    /// When the scene's animation clock started: GPUI counts every
    /// `TimedTransformation` from the app's start, and that isn't public,
    /// so `init` notes it as the app starts (a few ms after; too little
    /// to see).
    static EPOCH: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// The frames drawn with the mark above the message field.
    pub(crate) static ABOVE: Cell<usize> = const { Cell::new(0) };
}

/// Note the scene clock's start (`app::init`).
pub fn init(cx: &App) {
    EPOCH.with(|e| e.set(Some(cx.background_executor().now())));
}

/// How long the scene's clock has run, if it's known.
pub(crate) fn elapsed(cx: &App) -> Option<Duration> {
    EPOCH.with(|e| e.get()).map(|epoch| cx.background_executor().now().saturating_duration_since(epoch))
}

/// How a layer moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Move {
    Still,
    /// Round its middle, one turn in this many ms; negative: the other way.
    Turn(i32),
}

/// One layer of the mark: its file (`icons/<file>.svg`), its colour, where
/// its middle is in the icon, and how it moves.
#[derive(Clone, Copy)]
pub(crate) struct Layer {
    pub file: &'static str,
    tone: Tone,
    pub middle: (f32, f32),
    pub moves: Move,
}

/// The icon's units: its middle, and how many of them a file is wide.
const MIDDLE: (f32, f32) = (512., 512.);
const WIDE: f32 = 816.;

const fn on(file: &'static str, tone: Tone, moves: Move) -> Layer {
    Layer { file, tone, middle: MIDDLE, moves }
}

/// Back to front. The openings are where the icon's branch cuts its rings.
/// The inner ring is in the heart's colour: pink on pink couldn't be seen
/// turning at this size.
pub(crate) const LAYERS: [Layer; 5] = [
    on("log-face", Tone::Light, Move::Still),
    on("log-open-rim", Tone::Outer, Move::Turn(1400)),
    Layer { file: "log-open-outer", tone: Tone::Pink, middle: (516., 512.), moves: Move::Turn(-900) },
    Layer { file: "log-open-inner", tone: Tone::Heart, middle: (486., 536.), moves: Move::Turn(800) },
    on("log-open-heart", Tone::Heart, Move::Still),
];

/// How often the scene moves the mark.
const FPS: f32 = 60.;

impl Move {
    pub(crate) fn timed(self) -> Option<TimedTransformation> {
        let Move::Turn(ms) = self else { return None };
        let whole = gpui::radians(std::f32::consts::TAU * ms.signum() as f32);
        let t = TimedTransformation::new(Duration::from_millis(ms.unsigned_abs().into())).to(Transformation::rotate(whole));
        Some(t.with_max_fps(FPS))
    }
}

/// The mark, `side` points square: turning if `moving` (never under Reduce
/// Motion).
pub fn mark(side: f32, moving: bool, cx: &App) -> AnyElement {
    let moving = moving && !cx.reduce_motion();
    let drawn = LAYERS.iter().map(|l| {
        let at = |x: f32, middle: f32| px((x - middle) * side / WIDE);
        let t = l.moves.timed().filter(|_| moving);
        layer(l.file, side, tone(l.tone), t).left(at(l.middle.0, MIDDLE.0)).top(at(l.middle.1, MIDDLE.1))
    });
    div()
        .debug_selector(|| "working-mark".into())
        .relative()
        .flex_none()
        .size(px(side))
        .children(drawn)
        .when(moving, |d| {
            // For the tests: which one moves.
            let which = if side == LIVE { "live-sign-moving" } else { "mark-moving" };
            d.child(div().absolute().size_full().debug_selector(move || which.into()))
        })
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Outer,
    Light,
    Pink,
    Heart,
}

/// "Rings in the accent colour" (Settings › AI): stored as "1" when on.
pub const RINGS_ACCENT_KEY: &str = "ai.rings_accent";
thread_local! {
    /// The app's thread's, as the theme is (tests run side by side).
    static RINGS_ACCENT: Cell<bool> = const { Cell::new(false) };
}

/// "Rings in the accent colour" on or off: from the next frame.
pub fn set_rings_accent(on: bool) {
    RINGS_ACCENT.set(on);
}

fn tone(t: Tone) -> Hsla {
    let dark = crate::theme::dark();
    if RINGS_ACCENT.get() {
        accent_tone(t, crate::theme::accent(), dark, crate::design::color::agent_surface())
    } else if t == Tone::Outer && dark {
        let white = gpui::rgb(0xffffff).into();
        stand_out(gpui::rgb(icon_tone(t, dark)).into(), white, crate::design::color::agent_surface())
    } else {
        gpui::rgb(icon_tone(t, dark)).into()
    }
}

/// The icon's Purpleheart; on Heartwood dark, the outer ring in the
/// heart's colour, as the icon's near-black would vanish (and `tone`
/// lightens that just enough to stand 3:1 against the AI panel).
pub(crate) fn icon_tone(t: Tone, dark: bool) -> u32 {
    match t {
        Tone::Outer if dark => 0x7a2d5c,
        Tone::Outer => 0x3e1430,
        Tone::Light => 0xf7e6ee,
        Tone::Pink => 0xe6a3cc,
        Tone::Heart => 0x7a2d5c,
    }
}

/// The rings in `accent`: the heart its light colour, the pink its dark
/// one, the face that mixed 70% toward white; the outer ring the light
/// colour, halved toward black on a light page, then darkened or
/// lightened just enough to stand 3:1 against `surface`. With Purpleheart
/// this is the icon's, within a hair (a brighter outer ring on dark).
pub(crate) fn accent_tone(t: Tone, accent: crate::theme::Accent, dark: bool, surface: Hsla) -> Hsla {
    use crate::design::mix;
    let (light, lighter, _) = accent.colors();
    let (light, lighter): (Hsla, Hsla) = (gpui::rgb(light).into(), gpui::rgb(lighter).into());
    let (white, black): (Hsla, Hsla) = (gpui::rgb(0xffffff).into(), gpui::rgb(0x000000).into());
    match t {
        Tone::Heart => light,
        Tone::Pink => lighter,
        Tone::Light => mix(lighter, white, 0.7),
        Tone::Outer => {
            let (start, away) = if dark { (light, white) } else { (mix(light, black, 0.49), black) };
            stand_out(start, away, surface)
        }
    }
}

/// `start` moved toward `away` in steps of 5%, just far enough to stand
/// 3:1 against `surface`.
fn stand_out(start: Hsla, away: Hsla, surface: Hsla) -> Hsla {
    let mut c = start;
    for step in 1..=20 {
        if contrast(c, surface) >= MIN_CONTRAST {
            break;
        }
        c = crate::design::mix(start, away, step as f32 * 0.05);
    }
    c
}

/// WCAG's figure for graphics: the outer ring against the panel.
pub(crate) const MIN_CONTRAST: f32 = 3.;

/// The WCAG contrast of two colours.
pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let c = gpui::Rgba::from(c);
        let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// One layer, `side` points square, at the mark's origin.
fn layer(name: &'static str, side: f32, color: Hsla, t: Option<TimedTransformation>) -> gpui::Div {
    let svg = icon(name, side, color);
    let svg = match t {
        Some(t) => svg.with_timed_transformation(t),
        None => svg,
    };
    div().absolute().top_0().left_0().size(px(side)).child(svg)
}

/// What the assistant is doing, from Send until the turn is over: the mark
/// is at the transcript's end that long.
pub fn working(chat: &Chat) -> Option<Activity> {
    chat.agent_streaming.then(|| chat.activity.clone())
}

/// Whether the caret shows at the end of the reply: while its text
/// streams.
pub fn caret_shown(chat: &Chat) -> bool {
    chat.agent_streaming && !chat.call_coming() && matches!(chat.agent_log.last(), Some(Line::Assistant(t)) if !t.is_empty())
}

/// The caret at the end of a streaming reply: a thin bar.
pub const CARET: &str = "\u{258F}";

/// The state in words for VoiceOver: "Thinking", "Searching your notes".
pub fn spoken(a: &Activity) -> String {
    a.line().trim_end_matches('\u{2026}').replace("Searching", "Searching your notes")
}

/// How wide the mark is: at the transcript's end, above the message field,
/// and as Live's sign.
pub const SIDE: f32 = 26.;
pub const SMALL: f32 = 14.;
const LIVE: f32 = 16.;

/// At the transcript's end: the mark and the state's words (`words`:
/// the running step's own, `Chat::state_words`).
pub fn placeholder(a: &Activity, words: &str, cx: &App) -> AnyElement {
    div()
        .id("agent-working")
        .debug_selector(|| "agent-working".into())
        .aria_label(if words == a.line() { spoken(a) } else { words.trim_end_matches('\u{2026}').to_string() })
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_none().debug_selector(|| "agent-working-mark".into()).child(mark(SIDE, true, cx)))
        .child(
            div()
                .debug_selector(|| "agent-working-words".into())
                // A long search stays inside the panel ("…").
                .min_w_0()
                .truncate()
                .text_size(px(crate::design::shape::ui_small()))
                .text_color(crate::design::color::muted_foreground())
                .child(words.to_string()),
        )
        .into_any_element()
}

/// Live's state, by its badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveSign {
    Listening,
    Thinking,
    Speaking,
}

impl LiveSign {
    fn words(self) -> &'static str {
        match self {
            LiveSign::Listening => "Listening",
            LiveSign::Thinking => "Thinking",
            LiveSign::Speaking => "Answering",
        }
    }
}

/// Live's state: listening, thinking once you've spoken, speaking while
/// its answer comes (or is said); None when Live is off.
pub fn live_sign(live_on: bool, chat: &Chat) -> Option<LiveSign> {
    if !live_on {
        return None;
    }
    let answering = matches!(chat.agent_log.last(), Some(Line::Assistant(t)) if !t.is_empty());
    Some(if chat.voice.speaking() || (chat.agent_streaming && answering) {
        LiveSign::Speaking
    } else if chat.agent_streaming {
        LiveSign::Thinking
    } else {
        LiveSign::Listening
    })
}

/// Live's sign: the mark, still while it listens, and its state in a word
/// if there's room (`word`). VoiceOver has it always.
pub fn live_sign_view(s: LiveSign, word: bool, cx: &App) -> AnyElement {
    div()
        .id("agent-live-sign")
        .debug_selector(|| "agent-live-sign".into())
        .aria_label(s.words())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(crate::design::shape::ui_caption()))
        .text_color(crate::design::color::muted_foreground())
        .child(mark(LIVE, s != LiveSign::Listening, cx))
        .when(word, |d| d.child(div().debug_selector(move || format!("live-sign-{}", s.words())).child(s.words())))
        .into_any_element()
}

#[cfg(test)]
#[path = "ai_mark_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "rings_accent_tests.rs"]
mod rings_accent_tests;
