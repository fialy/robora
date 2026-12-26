//! A recording's block (docs/tasks/recordings.md, part 3): its name, and
//! under it play or pause, the waveform and the time (`player`, a try's
//! too); while it records, the time and Stop.

use super::render::AudioAction;
use super::{Editor, EditorEvent, image};
use super::tries_block::WAVE_H;
use crate::clip::{ClipView, clock, time_text};
use crate::design::{Pointer, alpha, color, icons::icon, shape, text_field::TextField};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_core::{BlockId, BlockKind};
use std::cell::Cell;
use std::rc::Rc;

/// How far ← and → go, in seconds.
pub(super) const SKIP: f32 = 5.;
/// The block is no wider.
pub(super) const WIDEST: f32 = 480.;

/// The waveform being held, as it was when it was pressed.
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
    pub read_only: bool,
}

pub(super) fn clip_block(c: Clip, field: Option<Entity<TextField>>, base: Stateful<Div>, geom: &image::Geometry, cx: &mut Context<Editor>) -> AnyElement {
    let id = c.id;
    let file = c.recording.is_none().then(|| crate::recording::clip_file(c.src)).flatten();
    let there = file.is_some();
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
            .rounded(px(shape::radius()))
            // The button's own click, not the note's.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    // For clicks and the caret's place, as a picture's.
    let boxes = geom.clone();
    let place = canvas(move |bounds, _, _| _ = boxes.boxes.borrow_mut().insert(id, bounds), |_, _, _, _| {});
    let hover = SharedString::from(format!("audio-{}", id.0));
    // ⋯: its menu, as on a right-click.
    let more = button("audio-more")
        .size(px(20.))
        .cursor_control()
        .opacity(0.)
        .group_hover(hover.clone(), |s| s.opacity(1.))
        .when(c.lit, |d| d.opacity(1.))
        .hover(|d| d.bg(color::accent_hover()))
        .aria_label("More")
        .child(icon("ellipsis", 16., color::muted_foreground()))
        .on_click(cx.listener(move |ed, ev: &ClickEvent, _, cx| ed.open_clip_menu(id, ev.position(), cx)));
    let row = div().flex().items_center().gap(px(10.)).w_full();
    let block = div()
        .id(("audio-pill", id.0 as usize))
        .debug_selector(move || format!("audio-pill-{}", id.0))
        .group(hover)
        .relative()
        .w_full()
        .max_w(px(WIDEST))
        .flex()
        .flex_col()
        .gap(px(4.))
        .text_size(px(shape::ui_text()))
        .text_color(color::foreground())
        .child(place.absolute().top_0().left_0().size_full());
    let block = if let Some(t) = c.recording {
        block
            .child(
                row.child(div().flex_none().size(px(10.)).rounded_full().bg(color::destructive()))
                    .child(div().flex_1().min_w_0().child("Recording"))
                    .child(div().flex_none().text_color(color::muted_foreground()).child(clock(t)).debug_selector(move || format!("audio-time-{}", id.0)))
                    .child(
                        button("audio-stop")
                            .h(px(28.))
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
                    .child(more),
            )
            // While it records, a click beside its buttons does nothing.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    } else {
        let name = match field {
            Some(f) => name_field(id, f),
            None => div()
                .id(("audio-name", id.0 as usize))
                .debug_selector(move || format!("audio-name-{}", id.0))
                .flex_1()
                .min_w_0()
                .flex()
                // Selected: seen on its name.
                .child(div().min_w_0().px(px(4.)).mx(px(-4.)).rounded(px(shape::radius_small())).when(c.lit, |d| d.bg(color::selection())).child(c.name.clone()))
                .on_click(cx.listener(move |ed, ev: &ClickEvent, window, cx| {
                    if ev.click_count() == 2 {
                        ed.rename_clip(id, window, cx);
                    }
                }))
                .into_any_element(),
        };
        block
            .child(row.items_start().min_h(px(20.)).child(name).when(!c.read_only, |d| d.child(super::tries_block::another(id, cx))).child(more))
            .child(player(id, &c.name, file.as_deref(), c.view, c.len, false, cx))
            .when(!there, |d| d.child(div().text_size(px(shape::ui_small())).text_color(color::muted_foreground()).child("This recording is on another device.")))
    };
    base.child(block).into_any_element()
}

/// Play or pause, the waveform (press or drag to go elsewhere) and the
/// time of recording `id`; without its `file`, a plain line. A try's
/// (`tried`) becomes the one its group shows.
pub(super) fn player(id: BlockId, name: &str, file: Option<&std::path::Path>, view: ClipView, len: f32, tried: bool, cx: &mut Context<Editor>) -> Div {
    let there = file.is_some();
    let peaks = file.and_then(|f| crate::wave::of(f, cx));
    let (look, verb) = if view.playing { ("pause", "Pause") } else { ("play", "Play") };
    let tone = if there { color::foreground() } else { alpha(color::muted_foreground(), 0.5) };
    let play = div()
        .id(("audio-play", id.0 as usize))
        .debug_selector(move || format!("audio-play-{}", id.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(WAVE_H))
        .rounded(px(shape::radius()))
        .aria_label(format!("{verb}, {name}, {}", clock(len.round())))
        .child(icon(look, 16., tone))
        // The button's own click, not the note's.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(there, |d| {
            d.cursor_control().hover(|d| d.bg(color::accent_hover())).on_click(cx.listener(move |ed, _, _, cx| {
                if tried {
                    ed.choose_try(id);
                }
                cx.emit(EditorEvent::Audio(AudioAction::Toggle(id)));
            }))
        });
    let place = Rc::new(Cell::new(Bounds::default()));
    let pressed = place.clone();
    let wave = div()
        .id(("audio-bar", id.0 as usize))
        .debug_selector(move || format!("audio-bar-{}", id.0))
        .aria_label(format!("Position, {}", time_text(view.at, len)))
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(WAVE_H))
        .child(canvas(move |b, _, _| place.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
        .child(crate::wave::wave(peaks, if len > 0. { view.at / len } else { 0. }, there, None))
        .when(there, |d| {
            d.cursor_control().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ed, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if tried {
                        ed.choose_try(id);
                    }
                    ed.start_scrub(id, pressed.get(), len, ev.position.x, cx);
                }),
            )
        });
    let time = div()
        .debug_selector(move || format!("audio-time-{}", id.0))
        .flex_none()
        .relative()
        .text_color(color::muted_foreground())
        // As wide as it gets, so the waveform stays put as it plays.
        .child(div().invisible().child(time_text(len, len).replace(|c: char| c.is_ascii_digit(), "0")))
        .child(div().absolute().top_0().right_0().child(if there { time_text(view.at, len) } else { clock(len.round()) }));
    div().flex().items_center().gap(px(10.)).child(play).child(wave).child(time)
}

/// The field a recording's name is changed in.
pub(super) fn name_field(id: BlockId, field: Entity<TextField>) -> AnyElement {
    div()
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
        .child(field)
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
    /// Recording `block`'s bar, at `bar`, is pressed at `x`.
    pub(super) fn start_scrub(&mut self, block: BlockId, bar: Bounds<Pixels>, len: f32, x: Pixels, cx: &mut Context<Self>) {
        self.scrub = Some(Scrub { block, bar, len });
        self.scrub_to(x, false, cx);
        cx.notify();
    }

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
