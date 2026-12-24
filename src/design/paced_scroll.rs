//! The glide's smoothed end for a plain scroll view (a `ScrollHandle`):
//! the editor's follower (`pace::Pacer`, as it is) behind a small adapter
//! that reads and sets the handle's offset, takes its trackpad wheel and
//! runs on its frames (`docs/tasks/scroll-views-settle.md`, step 2).
//!
//! Drawn just before the view it paces (`element`), so the offset it sets
//! is the one the view lays out with in the same frame. Under the same
//! switch as the editor's ("Smooth glide ends"): off, it takes nothing and
//! sets nothing, today's path exactly. Any other scroll wins and stops it:
//! the pacer's own check catches a move it didn't make (`scroll_to_bottom`,
//! a search hit, the scroll bar); a jump that may not move it (another
//! page in Settings) calls `stop`.

use super::pace::{self, Input, Pacer};
use gpui::{App, DispatchPhase, HitboxBehavior, IntoElement, ScrollDelta, ScrollEvent, ScrollHandle, Styled, Window, canvas, point, px};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct PacedScroll {
    pacer: Rc<RefCell<Pacer>>,
    handle: ScrollHandle,
}

impl PacedScroll {
    pub fn new(handle: &ScrollHandle) -> Self {
        PacedScroll { pacer: Rc::default(), handle: handle.clone() }
    }

    /// Something else took over the view (another page): the glide is
    /// over, and the rest of its events are taken and dropped, as after a
    /// jump the pacer sees itself, so the new place doesn't move by them.
    pub fn stop(&self) {
        self.pacer.borrow_mut().mouse_wheel();
    }

    pub fn running(&self) -> bool {
        self.pacer.borrow().running()
    }

    /// Drawn before the view (its earlier sibling): before the view's
    /// layout, the offset where the follower puts it, and the next frame
    /// asked for while a glide runs (none at rest); then the trackpad's
    /// wheel over the view, before the view's own. `taken`: each event it
    /// takes and moves the view by (not the dropped rest of a glide), with
    /// its `dy`, for what the view did with its own scroll event (the AI
    /// panel stops following the reply when scrolled up).
    pub fn element(&self, taken: impl Fn(f32, &mut Window, &mut App) + 'static) -> impl IntoElement {
        let (pacer, handle) = (self.pacer.clone(), self.handle.clone());
        let (wheel_pacer, wheel_handle) = (pacer.clone(), handle.clone());
        canvas(
            move |_, window, cx| {
                frame(&pacer, &handle, window, cx);
                window.insert_hitbox(handle.bounds(), HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| {
                let (pacer, handle) = (wheel_pacer.clone(), wheel_handle.clone());
                let taken = Rc::new(taken);
                window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !pace::on() {
                        return;
                    }
                    if !handle.bounds().contains(&e.position) || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let ScrollDelta::Pixels(d) = e.delta else {
                        pacer.borrow_mut().mouse_wheel();
                        return;
                    };
                    if d.x.abs() > d.y.abs() {
                        return;
                    }
                    let (ph, mo) = pace::phases();
                    let input = Input::from_phases(ph, mo);
                    let (top, max) = place(&handle);
                    if pacer.borrow_mut().wheel(cx.background_executor().now(), f32::from(d.y), input, top, max) {
                        cx.stop_propagation();
                        // Only an event it moves the view by: the rest of a
                        // glide dropped after a jump is nobody's.
                        if !pacer.borrow().dropping() {
                            taken(f32::from(d.y), window, cx);
                        }
                        // Drawn on the screen's next frame, as the follower's
                        // own frames are: not one more at the event's time.
                        window.on_next_frame(|window, _| window.refresh());
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

/// The view's top (points scrolled down) and its furthest.
fn place(handle: &ScrollHandle) -> (f32, f32) {
    (-f32::from(handle.offset().y), f32::from(handle.max_offset().y))
}

fn frame(pacer: &RefCell<Pacer>, handle: &ScrollHandle, window: &mut Window, cx: &mut App) {
    if !pace::on() {
        pacer.borrow_mut().stop();
        return;
    }
    let (top, max) = place(handle);
    let dp = 1. / window.scale_factor();
    let (want, more) = pacer.borrow_mut().frame(cx.background_executor().now(), top, max, dp);
    if let Some(want) = want {
        handle.set_offset(point(handle.offset().x, px(-want)));
    }
    if more {
        window.request_animation_frame();
    }
}

#[cfg(test)]
#[path = "paced_scroll_tests.rs"]
pub(crate) mod tests;
