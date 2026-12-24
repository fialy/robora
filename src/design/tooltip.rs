//! A text tooltip: `.tip("Study", None)` on any element with an id
//! (`Tipped`), or `.tip("Back", key_of(&NavBack, cx))` to add the
//! shortcut, read from the bindings. Dark on light and light on dark
//! (shadcn's `primary` pair), radius 10, 12×6 padding, 12pt text.

use super::{color, shape, text};
use gpui::*;
use std::time::Duration;

/// How long the pointer rests on an element before its tooltip shows.
pub const DELAY: Duration = Duration::from_millis(500);

/// The one way an element gets its tooltip: the words, the key beside
/// them (dimmed) when there is one, shown after `DELAY`.
pub trait Tipped: StatefulInteractiveElement {
    /// The tooltip, and `label` as the name VoiceOver speaks.
    fn tip(self, label: impl Into<SharedString>, key: Option<SharedString>) -> Self {
        let label = label.into();
        self.aria_label(label.clone()).tip_keeping_name(label, key)
    }

    /// The tooltip alone, for an element that has its own spoken name
    /// (`aria_label`).
    fn tip_keeping_name(self, label: impl Into<SharedString>, key: Option<SharedString>) -> Self {
        let label = label.into();
        self.tooltip(move |_, cx| cx.new(|_| Tip(label.clone(), key.clone())).into()).tooltip_show_delay(DELAY)
    }

    /// A tooltip of any length (a web address): it wraps. The element
    /// keeps its own spoken name.
    fn tip_wrapped(self, label: impl Into<SharedString>) -> Self {
        self.tooltip(wrapped(label)).tooltip_show_delay(DELAY)
    }
}

impl<E: StatefulInteractiveElement> Tipped for E {}

#[cfg(test)]
thread_local! {
    static SHOWN: std::cell::RefCell<Option<(String, Option<String>)>> = const { std::cell::RefCell::new(None) };
}

/// The words and key of the tooltip drawn last, for the tests.
#[cfg(test)]
pub fn last_shown() -> Option<(String, Option<String>)> {
    SHOWN.with(|s| s.borrow().clone())
}

/// Forgets it, before a test's next hover.
#[cfg(test)]
pub fn forget_shown() {
    SHOWN.with(|s| *s.borrow_mut() = None);
}

/// A builder for a label of any length (a web address): it wraps.
fn wrapped(label: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    move |_, cx| cx.new(|_| Wrapped(label.clone())).into()
}

struct Wrapped(SharedString);

impl Render for Wrapped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        bubble(self.0.clone()).debug_selector(|| "tooltip".into()).whitespace_normal().max_w(px(420.))
    }
}

struct Tip(SharedString, Option<SharedString>);

/// The tooltip's look, for one placed by hand (a link's URL in the
/// editor, where the element under the pointer is a text run).
pub fn bubble(label: impl Into<SharedString>) -> Div {
    div()
        .px(px(shape::tip_px()))
        .py(px(shape::tip_py()))
        .rounded(px(shape::tip_r()))
        .bg(color::tooltip())
        .text_color(color::tooltip_foreground())
        .text_size(px(text::XS))
        .line_height(px(text::XS_LINE))
        .whitespace_nowrap()
        .child(label.into())
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        SHOWN.with(|s| *s.borrow_mut() = Some((self.0.to_string(), self.1.as_ref().map(|k| k.to_string()))));
        div()
            .debug_selector(|| "tooltip".into())
            .px(px(shape::tip_px()))
            .py(px(shape::tip_py()))
            .rounded(px(shape::tip_r()))
            .bg(color::tooltip())
            .text_color(color::tooltip_foreground())
            .text_size(px(text::XS))
            .line_height(px(text::XS_LINE))
            .whitespace_nowrap()
            .flex()
            .gap(px(8.))
            .child(self.0.clone())
            .children(
                self.1
                    .clone()
                    .map(|k| div().text_color(color::tooltip_key()).child(k)),
            )
    }
}
