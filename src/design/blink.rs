//! The text cursor's blink, the same in notes and text fields: 500 ms on
//! and off, solid for a moment after a key, a click or a move, and at
//! rest (solid) after a minute with none.
//!
//! One for the whole app, as only one place has the keys. The caret asks
//! `shown` as it's painted, which also keeps the timer going: a caret
//! that isn't painted (no focus, a selection, scrolled out of view) or is
//! in a window behind has none. A blink redraws the window and tells
//! nobody: no editor or field is notified, so nothing is saved.

use gpui::*;
use std::time::Duration;

const BLINK: Duration = Duration::from_millis(500);
/// A minute of blinks, the last one on.
const BLINKS: usize = 120;

/// Which caret: its view, its block and offset there, the text's length,
/// and whether it's Vim's block.
pub(crate) type At = (EntityId, u64, usize, usize, bool);

struct Blink {
    on: bool,
    /// Painted since the last blink.
    drawn: bool,
    /// A minute went by: solid until something happens.
    resting: bool,
    at: Option<At>,
    timer: Option<Task<()>>,
}

struct Shared(Entity<Blink>);
impl Global for Shared {}

pub fn init(cx: &mut App) {
    let blink = cx.new(|_| Blink { on: true, drawn: false, resting: false, at: None, timer: None });
    cx.set_global(Shared(blink));
    // Every key, also one that changes nothing (half a Vim command).
    cx.intercept_keystrokes(|_, _, cx| touch(cx)).detach();
}

/// He did something: solid now, and blinking again from here.
pub fn touch(cx: &mut App) {
    let Some(b) = cx.try_global::<Shared>().map(|s| s.0.clone()) else { return };
    b.update(cx, |b, cx| {
        b.resting = false;
        if !b.on {
            b.on = true;
            cx.notify();
        }
        if b.timer.is_some() {
            b.start(cx);
        }
    });
}

/// Whether the caret at `at`, being painted now, is on.
pub(crate) fn shown(at: At, window: &Window, cx: &mut App) -> bool {
    let Some(b) = cx.try_global::<Shared>().map(|s| s.0.clone()) else { return true };
    if !window.is_window_active() || prefers_solid() {
        // Its blink ends here; the caret in the window in front keeps its.
        if b.read(cx).at.is_some_and(|a| a.0 == at.0) {
            b.update(cx, |b, _| b.stop());
        }
        return true;
    }
    b.update(cx, |b, cx| {
        if b.at.replace(at) != Some(at) {
            // Another caret, or it moved.
            b.stop();
            b.at = Some(at);
        }
        b.drawn = true;
        if b.timer.is_none() && !b.resting {
            b.start(cx);
        }
        b.on
    })
}

impl Blink {
    fn stop(&mut self) {
        *self = Blink { on: true, drawn: false, resting: false, at: None, timer: None };
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn(async move |this, cx| {
            for _ in 0..BLINKS {
                cx.background_executor().timer(BLINK).await;
                let go_on = this.update(cx, |b, cx| {
                    if !std::mem::take(&mut b.drawn) {
                        b.stop();
                        return false;
                    }
                    b.on = !b.on;
                    cx.notify();
                    true
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
            let _ = this.update(cx, |b, _| {
                b.resting = true;
                b.timer = None;
            });
        }));
    }
}

/// macOS's "Prefer non-blinking cursor" (System Settings, Accessibility).
/// Looked up at run time: it came with macOS 15.
#[cfg(not(test))]
fn prefers_solid() -> bool {
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_LAZY: c_int = 1;
    static ASK: OnceLock<Option<extern "C" fn() -> bool>> = OnceLock::new();
    ASK.get_or_init(|| unsafe {
        let lib = dlopen(c"/System/Library/Frameworks/Accessibility.framework/Accessibility".as_ptr(), RTLD_LAZY);
        if lib.is_null() {
            return None;
        }
        let f = dlsym(lib, c"AXPrefersNonBlinkingTextInsertionIndicator".as_ptr());
        // SAFETY: declared `BOOL f(void)` in Accessibility/AXSettings.h.
        (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, extern "C" fn() -> bool>(f))
    })
    .is_some_and(|ask| ask())
}

#[cfg(test)]
thread_local! {
    pub(crate) static SOLID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The carets of the frames drawn: whose, in which block, and painted
    /// or hidden by a blink.
    pub(crate) static CARETS: std::cell::RefCell<Vec<(EntityId, u64, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn prefers_solid() -> bool {
    SOLID.get()
}

/// A timer is running.
#[cfg(test)]
pub(crate) fn ticking(cx: &App) -> bool {
    cx.global::<Shared>().0.read(cx).timer.is_some()
}

#[cfg(test)]
#[path = "blink_tests.rs"]
mod tests;
