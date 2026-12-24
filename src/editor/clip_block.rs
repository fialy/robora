//! A recording's block (docs/tasks/recordings.md, part 3): play or pause,
//! its name, the time, and the bar; while it records, the time and Stop.

use super::render::AudioAction;
use super::{Editor, EditorEvent, image};
use crate::clip::{ClipView, Glide, clock, time_text};
use crate::design::{Pointer, color, icons::icon, shape, text_field::TextField};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{BlockId, BlockKind};
use std::cell::Cell;
use std::rc::Rc;

/// How far ← and → go, in seconds.
pub(super) const SKIP: f32 = 5.;
/// The block is no wider: `clip-bar.svg`'s width.
const WIDEST: f32 = 480.;
/// The area to grab, the bar's own height, and its knob's.
const GRAB: f32 = 16.;
const BAR: f32 = 3.;
const KNOB: f32 = 10.;

/// The bar being held, as it was when it was pressed.
pub(super) struct Scrub {
    block: BlockId,
    bar: Bounds<Pixels>,
    len: f32,
}

/// What the block shows.
pub(super) struct Clip<'a> {
    pub id: BlockId,
    pub name: String,
    pub src: &'a str,
    pub len: f32,
    /// How long it has recorded, while it does.
    pub recording: Option<f32>,
    pub view: ClipView,
    pub lit: bool,
}

pub(super) fn clip_block(c: Clip, field: Option<Entity<TextField>>, base: Stateful<Div>, geom: &image::Geometry, scale: f32, cx: &mut Context<Editor>) -> AnyElement {
    let id = c.id;
    let runs = c.recording.is_some();
    let there = !runs && crate::recording::clip_file(c.src).is_some();
    #[cfg(test)]
    tests::drawn(&c, there);
    let button = |name: &'static str| {
        div()
            .id((name, id.0 as usize))
            .debug_selector(move || format!("{name}-{}", id.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(28.))
            .rounded(px(shape::radius()))
            // The button's own click, not the note's.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    let muted = |s: String| div().flex_none().text_color(color::muted_foreground()).child(s);
    let row = div().flex().items_start().gap(px(10.)).w_full();
    let inside = if let Some(t) = c.recording {
        row.items_center()
            .child(div().flex_none().size(px(10.)).rounded_full().bg(color::destructive()))
            .child(div().flex_1().min_w_0().child("Recording"))
            .child(muted(clock(t)).debug_selector(move || format!("audio-time-{}", id.0)))
            .child(
                button("audio-stop")
                    .px(px(10.))
                    .gap(px(6.))
                    .border_1()
                    .border_color(color::border())
                    .bg(color::background())
                    .cursor_control()
                    .hover(|d| d.bg(color::accent_hover()))
                    .aria_label(format!("Stop recording, {}", clock(t)))
                    .child(div().size(px(9.)).rounded(px(2.)).bg(color::destructive()))
                    .child("Stop")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::Audio(AudioAction::StopRecording(id))))),
            )
    } else {
        let (look, verb) = if c.view.playing { ("pause", "Pause") } else { ("play", "Play") };
        let tone = if there { color::foreground() } else { color::muted_foreground().opacity(0.5) };
        let play = button("audio-play")
            .w(px(28.))
            .aria_label(format!("{verb}, {}, {}", c.name, clock(c.len.round())))
            .child(icon(look, 16., tone))
            .when(there, |d| d.cursor_control().hover(|d| d.bg(color::accent_hover())).on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::Audio(AudioAction::Toggle(id))))));
        let time = if there { time_text(c.view.at, c.len) } else { clock(c.len.round()) };
        let name = match field {
            Some(f) => div()
                .debug_selector(move || format!("audio-rename-{}", id.0))
                .flex_1()
                .min_w_0()
                .px(px(6.))
                .rounded(px(shape::radius_small()))
                .border_1()
                .border_color(color::ring())
                .bg(color::field())
                // The field's own presses, not the note's.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(f)
                .into_any_element(),
            None => div()
                .id(("audio-name", id.0 as usize))
                .debug_selector(move || format!("audio-name-{}", id.0))
                .flex_1()
                .min_w_0()
                .child(c.name.clone())
                .on_click(cx.listener(move |ed, ev: &ClickEvent, window, cx| {
                    if ev.click_count() == 2 {
                        ed.rename_clip(id, window, cx);
                    }
                }))
                .into_any_element(),
        };
        let top = div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(name)
            .child(muted(time).debug_selector(move || format!("audio-time-{}", id.0)));
        row.child(play).child(
            div().flex_1().min_w_0().flex().flex_col().pt(px(4.)).child(top).child(if there {
                bar(id, c.view, c.len, scale, cx)
            } else {
                div().text_color(color::muted_foreground()).child("This recording is on another device.").into_any_element()
            }),
        )
    };
    // ⋯: its menu, as on a right-click.
    let hover = SharedString::from(format!("audio-{}", id.0));
    let more = button("audio-more")
        .w(px(24.))
        .cursor_control()
        .opacity(0.)
        .group_hover(hover.clone(), |s| s.opacity(1.))
        .when(c.lit, |d| d.opacity(1.))
        .hover(|d| d.bg(color::accent_hover()))
        .aria_label("More")
        .child(icon("ellipsis", 16., color::muted_foreground()))
        .on_click(cx.listener(move |ed, ev: &ClickEvent, _, cx| ed.open_clip_menu(id, ev.position(), cx)));
    let inside = inside.child(more);
    // For clicks and the caret's place, as a picture's.
    let boxes = geom.clone();
    let place = canvas(move |bounds, _, _| _ = boxes.boxes.borrow_mut().insert(id, bounds), |_, _, _, _| {});
    let pill = div()
        .id(("audio-pill", id.0 as usize))
        .debug_selector(move || format!("audio-pill-{}", id.0))
        .group(hover)
        .relative()
        .w_full()
        .max_w(px(WIDEST))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .bg(if runs { color::destructive_soft() } else { color::muted() })
        .border_color(match (runs, c.lit) {
            (true, _) => color::destructive(),
            (_, true) => color::ring(),
            _ => color::border(),
        })
        .text_size(px(shape::ui_text()))
        .text_color(color::foreground())
        .child(place.absolute().top_0().left_0().size_full())
        .child(inside)
        // While it records, a click beside its buttons does nothing.
        .when(runs, |d| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()));
    base.child(pill).into_any_element()
}

/// The bar: how far it is, and where to press or drag to go elsewhere.
fn bar(id: BlockId, view: ClipView, len: f32, scale: f32, cx: &mut Context<Editor>) -> AnyElement {
    let place = Rc::new(Cell::new(Bounds::default()));
    let pressed = place.clone();
    div()
        .id(("audio-bar", id.0 as usize))
        .debug_selector(move || format!("audio-bar-{}", id.0))
        .aria_label(format!("Position, {}", time_text(view.at, len)))
        .relative()
        .w_full()
        .h(px(GRAB))
        .cursor_control()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ed, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                ed.scrub = Some(Scrub { block: id, bar: pressed.get(), len });
                ed.scrub_to(ev.position.x, false, cx);
                cx.notify();
            }),
        )
        .child(
            canvas(
                move |bounds, window, cx| {
                    place.set(bounds);
                    let mut el = drawn_bar(view, len, f32::from(bounds.size.width), scale, cx);
                    el.layout_as_root(bounds.size.into(), window, cx);
                    el.prepaint_at(bounds.origin, window, cx);
                    el
                },
                |_, mut el, window, cx| el.paint(window, cx),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

/// Where the coloured line ends, with the knob at `x`. Never quite at 0:
/// out of sight, it wouldn't be drawn as it grows either (`Glide`). The
/// knob covers that point.
pub(crate) fn line_end(x: f32) -> f32 {
    x.max(1.)
}

fn drawn_bar(view: ClipView, len: f32, w: f32, scale: f32, cx: &App) -> AnyElement {
    let x = if len > 0. { (view.at / len).clamp(0., 1.) * w } else { 0. };
    // Moving in the scene; under Reduce Motion, once a second.
    let glide = (view.moving && len > 0. && !crate::design::motion::system_reduced())
        .then(|| crate::ai_mark::elapsed(cx))
        .flatten()
        .and_then(|t| Glide::new(w / len, t));
    let moved = |s: Svg, x: f32| match glide {
        Some(g) => s.with_timed_transformation(g.timed(x, scale)),
        None => s.with_transformation(Transformation::translate(point(px(x), px(0.)))),
    };
    let fill = svg().path("icons/clip-bar.svg").w(px(WIDEST)).h(px(BAR)).text_color(color::primary());
    let knob = svg().path("icons/clip-knob.svg").size(px(KNOB)).text_color(color::primary());
    div()
        .relative()
        .size_full()
        .child(
            div()
                .absolute()
                .top(px((GRAB - BAR) / 2.))
                .left_0()
                .w_full()
                .h(px(BAR))
                .bg(color::muted_foreground().opacity(0.3))
                .overflow_hidden()
                // Its right end is where it is.
                .child(moved(fill, line_end(x) - w).absolute().top_0().left(px(w - WIDEST))),
        )
        .child(moved(knob, x).absolute().top(px((GRAB - KNOB) / 2.)).left(px(-KNOB / 2.)))
        .into_any_element()
}

/// While the bar is held: the mouse anywhere in the window.
pub(super) fn follow(editor: Entity<Editor>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let e = editor.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    e.update(cx, |ed, cx| match ev.pressed_button {
                        Some(MouseButton::Left) => ed.scrub_to(ev.position.x, false, cx),
                        // Let go somewhere we didn't see: where it was.
                        _ => ed.end_scrub(None, cx),
                    });
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                    editor.update(cx, |ed, cx| ed.end_scrub(Some(ev.position.x), cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

impl Editor {
    fn scrub_to(&mut self, x: Pixels, done: bool, cx: &mut Context<Self>) {
        let Some(s) = &self.scrub else { return };
        let part = (x - s.bar.left()) / s.bar.size.width.max(px(1.));
        cx.emit(EditorEvent::Audio(AudioAction::Seek { block: s.block, to: part * s.len, done }));
    }

    pub(super) fn end_scrub(&mut self, x: Option<Pixels>, cx: &mut Context<Self>) {
        let Some(s) = &self.scrub else { return };
        let at = self.clips.iter().find(|(id, _)| *id == s.block).map_or(0., |(_, c)| c.at);
        let x = x.unwrap_or_else(|| s.bar.left() + s.bar.size.width * (at / s.len.max(f32::EPSILON)));
        self.scrub_to(x, true, cx);
        self.scrub = None;
        cx.notify();
    }

    /// `doc` replaces the note: a held bar is let go. If the recording is
    /// in `doc` too (the note was only reloaded), it goes on from there.
    pub(super) fn drop_scrub(&mut self, doc: &learning_skills_core::Document, cx: &mut Context<Self>) {
        let Some(id) = self.scrub.as_ref().map(|s| s.block) else { return };
        let same = self.clip(id).is_some_and(|(b, _)| doc.blocks.iter().any(|d| d.id == id && d.kind == b.kind));
        if same {
            self.end_scrub(None, cx);
        }
        self.scrub = None;
    }

    /// The recording that's selected, for Space, ← and →: one that can
    /// play. (In Vim's Normal mode Vim has the keys before this.)
    pub(super) fn selected_clip(&self) -> Option<BlockId> {
        let sel = self.core.sel.filter(|s| s.is_collapsed())?;
        let b = self.core.doc.blocks.iter().find(|b| b.id == sel.caret.block)?;
        matches!(&b.kind, BlockKind::Audio { src, .. } if crate::recording::clip_file(src).is_some()).then_some(b.id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// A recording's block as it was last drawn, and how often it was.
    #[derive(Clone, Debug, Default)]
    pub struct Drawn {
        pub times: usize,
        pub view: ClipView,
        pub recording: Option<f32>,
        /// Its file is on this Mac.
        pub there: bool,
        pub lit: bool,
    }

    thread_local! {
        static DRAWN: RefCell<HashMap<BlockId, Drawn>> = RefCell::default();
    }

    pub(super) fn drawn(c: &Clip, there: bool) {
        DRAWN.with_borrow_mut(|all| {
            let d = all.entry(c.id).or_default();
            *d = Drawn { times: d.times + 1, view: c.view, recording: c.recording, there, lit: c.lit };
        });
    }

    pub fn last(block: BlockId) -> Drawn {
        DRAWN.with_borrow(|all| all.get(&block).cloned().unwrap_or_default())
    }
}
