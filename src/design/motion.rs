//! The app's motion: 150 ms fades, eased out. Menus and popovers
//! fade in, toasts fade in and out, a sidebar row's buttons fade in on
//! hover, and the overlay scrollbar fades out. Nothing else moves; panels
//! show and hide at once. One window is an exception the owner chose
//! (2026-12-26): the video window's buttons and numbers rise, sink and grow
//! (`video_look`), and stand still when [`reduced`]. The Ink theme has its own two durations
//! ([`pop`], [`settle`]).
//!
//! With macOS's "Reduce motion" on, or "Fade menus and popovers" off
//! (Settings › Appearance), there are no fades: things appear and go at
//! once. macOS's setting is read once at launch ([`init`]); ours as it
//! changes ([`set_fades`]).

use gpui::{Animation, AnimationExt, AnyElement, ElementId, IntoElement, Styled};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const FADE: Duration = Duration::from_millis(150);

/// What pops in (menus, popups, a row's buttons, a tab): `FADE`; Ink's
/// is quicker, 120 ms.
pub fn pop() -> Duration {
    if crate::theme::theme() == crate::theme::Theme::Ink { Duration::from_millis(120) } else { FADE }
}

/// What settles in and leaves (a toast, the scrollbar going): `FADE`;
/// Ink's is slower, 200 ms.
pub fn settle() -> Duration {
    if crate::theme::theme() == crate::theme::Theme::Ink { Duration::from_millis(200) } else { FADE }
}

static REDUCED: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// The app's thread's, as the theme is (tests run side by side).
    static NO_FADES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Where "Fade menus and popovers" is stored: "0" off, anything else on.
pub const FADES_KEY: &str = "look.fades";

/// Read "Reduce motion" (System Settings → Accessibility → Display).
pub fn init() {
    REDUCED.store(system_reduces_motion(), Ordering::Relaxed);
}

/// No fades: "Reduce motion" is on, or fades are turned off.
pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed) || NO_FADES.get()
}

/// macOS's "Reduce motion" alone, for what moves without being a fade (a
/// recording's bar, which shows where playback is).
pub fn system_reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// "Fade menus and popovers" on or off.
pub fn set_fades(on: bool) {
    NO_FADES.set(!on);
}

/// Ease-out (quintic) over `t` in 0..=1, as GPUI's `ease_out_quint`.
pub fn ease_out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(5)
}

fn animation(over: Duration) -> Animation {
    Animation::new(over).with_easing(ease_out)
}

/// `e` fading in when it first appears, over `pop()`. `id` keeps the fade
/// from playing again on later frames; a new id plays it again.
pub fn fade_in<E: IntoElement + Styled + 'static>(e: E, id: impl Into<ElementId>) -> AnyElement {
    fade_in_over(e, id, pop())
}

/// A toast fading in: as `fade_in`, over `settle()`.
pub fn settle_in<E: IntoElement + Styled + 'static>(e: E, id: impl Into<ElementId>) -> AnyElement {
    fade_in_over(e, id, settle())
}

fn fade_in_over<E: IntoElement + Styled + 'static>(e: E, id: impl Into<ElementId>, over: Duration) -> AnyElement {
    if reduced() {
        return e.into_any_element();
    }
    e.with_animation(id, animation(over), |e, t| {
        #[cfg(test)]
        PLAYED.set(PLAYED.get() + 1);
        e.opacity(t)
    })
    .into_any_element()
}

/// `e` fading out (a toast on its way away). Drawn for `settle()`, then
/// gone from view; the caller removes it after that, by the same
/// `settle()`.
pub fn fade_out<E: IntoElement + Styled + 'static>(e: E, id: impl Into<ElementId>) -> AnyElement {
    if reduced() {
        return e.opacity(0.).into_any_element();
    }
    e.with_animation(id, animation(settle()), |e, t| {
        #[cfg(test)]
        PLAYED.set(PLAYED.get() + 1);
        e.opacity(1. - t)
    })
    .into_any_element()
}

#[cfg(test)]
thread_local! {
    /// Frames drawn with a fade under way.
    static PLAYED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One test at a time turns fades off.
#[cfg(test)]
pub(crate) static FADES_HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(target_os = "macos")]
fn system_reduces_motion() -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: `+[NSWorkspace sharedWorkspace]` and its
    // `accessibilityDisplayShouldReduceMotion` (macOS 10.12+) take no
    // arguments, return an object and a BOOL, and are safe from any thread.
    unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if ws.is_null() {
            return false;
        }
        let on: bool = msg_send![ws, accessibilityDisplayShouldReduceMotion];
        on
    }
}

#[cfg(not(target_os = "macos"))]
fn system_reduces_motion() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::{ease_out, system_reduces_motion};

    /// B(vi): every fade is 150 ms in the themes from before; Ink pops in
    /// 120 and settles in 200.
    #[test]
    fn the_fades_are_150_as_before_and_ink_has_its_own() {
        use crate::theme::{Theme, set_theme};
        for t in [Theme::Default, Theme::Studio, Theme::Paper] {
            set_theme(t);
            assert_eq!((super::pop(), super::settle()), (super::FADE, super::FADE), "{t:?}");
        }
        assert_eq!(super::FADE.as_millis(), 150);
        set_theme(Theme::Ink);
        assert_eq!((super::pop().as_millis(), super::settle().as_millis()), (120, 200));
        set_theme(Theme::Default);
    }

    #[test]
    fn ease_out_runs_from_0_to_1_fast_then_slow() {
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert!(ease_out(0.5) > 0.9, "most of the way by half time");
    }

    /// Fades off: they appear at once, with no fade drawn; on again, they
    /// fade.
    #[gpui::test]
    fn with_fades_off_nothing_fades(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};
        struct Shows;
        impl Render for Shows {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size(px(100.)).child(super::fade_in(div().size(px(20.)), "in")).child(super::fade_out(div().size(px(20.)), "out"))
            }
        }
        let _guard = super::FADES_HELD.lock().unwrap_or_else(|e| e.into_inner());
        if super::system_reduced() {
            return;
        }
        for on in [false, true] {
            super::set_fades(on);
            assert_eq!(super::reduced(), !on);
            super::PLAYED.set(0);
            let (_view, cx) = cx.add_window_view(|_, _| Shows);
            cx.run_until_parked();
            assert_eq!(super::PLAYED.get() > 0, on, "fades {on}");
        }
    }

    /// Another thread turning fades on, as another test's `app::init`
    /// does, leaves this thread's switch as it was.
    #[test]
    fn the_switch_is_this_threads_own() {
        super::set_fades(false);
        std::thread::spawn(|| super::set_fades(true)).join().unwrap();
        assert!(super::reduced(), "still off here");
        super::set_fades(true);
        std::thread::spawn(|| super::set_fades(false)).join().unwrap();
        assert_eq!(super::reduced(), super::system_reduced(), "still on here");
    }

    #[test]
    fn the_reduce_motion_setting_can_be_read() {
        // Whatever it's set to here; the call itself must work.
        let _ = system_reduces_motion();
    }
}
