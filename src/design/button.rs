//! The app's one text button (row 24; consistency items 2 and 4). Taken
//! from the AI panel's ask card, the one he sees daily: 12 × 5, UI text,
//! the default radius (6), Studio's control height.
//!
//! - **Primary:** the accent (never `accent`, the hover wash); Ink's is
//!   near-black, `color::button_primary`.
//! - **Secondary:** outlined, with the muted wash on hover.
//! - **Destructive:** the delete fill.
//!
//! Disabled: at 40%, no hover, no pointer. The caller adds `on_click`
//! only when it's enabled.

use super::{Pointer, color, shape};
use crate::ui::TitleBarExt;
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Destructive,
}

/// A kind's (fill, text, hover fill); `None` fill: outlined.
pub fn colors(kind: Kind) -> (Option<Hsla>, Hsla, Hsla) {
    match kind {
        Kind::Primary => (Some(color::button_primary()), color::button_primary_foreground(), color::button_primary_hover()),
        Kind::Secondary => (None, color::foreground(), color::muted()),
        Kind::Destructive => (Some(color::delete_fill()), color::delete_fill_foreground(), color::delete_fill()),
    }
}

/// A text button `label`, its id (and test selector) `id`.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind, enabled: bool) -> Stateful<Div> {
    let id = id.into();
    let selector = id.to_string();
    let (fill, text, hover) = colors(kind);
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_none()
        .px(px(12.))
        .py(px(5.))
        .when_some(shape::control_h(), |d, h| d.h(px(h)).py_0().flex().items_center())
        .rounded(px(shape::radius()))
        .text_size(px(shape::ui_text()))
        .no_drag()
        .text_color(text)
        .map(|d| match fill {
            Some(f) => d.bg(f),
            None => d.border_1().border_color(color::border()),
        })
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| d.cursor_control().hover(move |s| s.bg(hover)))
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::{Kind, color, colors};

    /// Primary is the button's own fill (the accent, but in Ink), never
    /// the hover wash; Secondary is outlined.
    #[test]
    fn the_kinds_colours() {
        let (fill, text, hover) = colors(Kind::Primary);
        assert_eq!(fill, Some(color::button_primary()));
        assert_ne!(fill, Some(color::accent()));
        assert_eq!(text, color::button_primary_foreground());
        assert_eq!(hover, color::button_primary_hover());
        assert_eq!(colors(Kind::Secondary).0, None);
        assert_eq!(colors(Kind::Destructive).0, Some(color::delete_fill()));
    }
}

/// Icon buttons (consistency item 19, decided for the owner): two sizes.
/// A toolbar's (title bar, note header, AI panel header) is a 28 square
/// with corners 8 and a 16pt icon. A row's own (a chip's ×, a tab's ×, a
/// Copy under a reply or on a code block) is drawn 20 square with corners
/// 4 and a 12pt icon, in a 28pt hit area that takes only 20 of the row.
pub const TOOL: f32 = 28.;
pub const TOOL_R: f32 = 8.;
pub const TOOL_ICON: f32 = 16.;
pub const INLINE: f32 = 20.;
pub const INLINE_ICON: f32 = 12.;
/// The least a click can land on, either size.
pub const HIT: f32 = 28.;

/// A toolbar's icon button. The caller adds its hover and tooltip.
pub fn icon_tool(id: impl Into<ElementId>, name: &'static str, icon_color: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(TOOL))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(TOOL_R))
        .child(super::icon(name, TOOL_ICON, icon_color))
}

/// A row's icon button, `wash` on hover (its ground's: the sidebar's or
/// the page's).
pub fn icon_inline(id: impl Into<ElementId>, name: &'static str, icon_color: Hsla, wash: Hsla) -> Stateful<Div> {
    const GROUP: &str = "icon-inline";
    div()
        .id(id)
        .group(GROUP)
        .flex_none()
        .size(px(HIT))
        .m(px(-(HIT - INLINE) / 2.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_control()
        .child(
            div()
                .size(px(INLINE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(shape::radius_small()))
                .group_hover(GROUP, move |d| d.bg(wash))
                .child(super::icon(name, INLINE_ICON, icon_color)),
        )
}
