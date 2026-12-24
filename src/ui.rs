//! Shared UI traits. `TitleBarExt` turns any interactive element into a
//! region that drags the window on press and zooms on double-press.

use gpui::{
    InteractiveElement, MouseButton, StatefulInteractiveElement, WindowControlArea,
};

/// Window chrome above the page's top line works like a native title bar: a
/// press drags the window, a double press zooms it (per the system setting).
/// Controls on the bar opt out with `no_drag`, so double-clicking them doesn't
/// zoom.
pub trait TitleBarExt: InteractiveElement + StatefulInteractiveElement + Sized {
    fn title_bar(self) -> Self {
        // Keep anything else from stealing the native caption action on Windows.
        if cfg!(target_os = "windows") {
            return self.occlude().window_control_area(WindowControlArea::Drag);
        }
        self.on_mouse_down(MouseButton::Left, |ev, window, _| match ev.click_count {
            1 => window.start_window_move(),
            2 => window.titlebar_double_click(),
            _ => {}
        })
    }

    fn no_drag(self) -> Self {
        let element = if cfg!(target_os = "windows") { self.occlude() } else { self };
        element.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}

impl<E: InteractiveElement + StatefulInteractiveElement> TitleBarExt for E {}
