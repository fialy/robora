//! The centred card over a dimmed window that the search (⌘K) and the
//! settings (⌘,) are drawn in: at most 880 × 620, with 24pt around it,
//! 72pt from the top; no border, the dialog shadow. A click on the
//! backdrop is the caller's (it closes); a click on the card stays there.

use super::{color, shadow};
use gpui::*;

pub const CARD_W: f32 = 880.;
/// An alert's card (a message and its buttons): narrower.
pub const ALERT_W: f32 = 520.;
pub const CARD_H: f32 = 620.;
pub const CARD_TOP: f32 = 72.;
pub const MARGIN: f32 = 24.;
/// Below this window width the card's side pane is dropped (the search's
/// preview; the settings' section list becomes tabs).
pub const NARROW_W: f32 = 640.;

/// The card's width and greatest height in a window of `view`.
pub fn card_size(view: Size<Pixels>) -> (f32, f32) {
    let (vw, vh) = (f32::from(view.width), f32::from(view.height));
    (CARD_W.min(vw - 2. * MARGIN).max(0.), CARD_H.min(vh - CARD_TOP - MARGIN).max(0.))
}

pub fn is_narrow(view: Size<Pixels>) -> bool {
    f32::from(view.width) < NARROW_W
}

/// The dimmed layer over the whole window, the card at its top centre.
pub fn backdrop() -> Div {
    div().absolute().inset_0().bg(color::scrim()).flex().items_start().justify_center().pt(px(CARD_TOP))
}

/// A card's look, written once (row 24, consistency item 10): radius 10
/// (`shape::dialog_r`, Ink's is 16),
/// the popover fill, the 1 pt hairline (the tokens' rule), the dialog
/// shadow. Clicks inside don't reach the backdrop. A column; the caller
/// gives the size.
pub fn surface(id: impl Into<ElementId>) -> Stateful<Div> {
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .rounded(px(super::shape::dialog_r()))
        .bg(color::popover())
        .border_1()
        .border_color(color::border())
        .shadow(shadow::dialog())
        // Nothing paints past the card's rounded edge.
        .overflow_hidden()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// The card itself, `view` sized: `surface`.
pub fn card(id: &'static str, view: Size<Pixels>) -> Stateful<Div> {
    let (w, h) = card_size(view);
    surface(id).w(px(w)).max_h(px(h))
}

/// An alert's card: `card`, `ALERT_W` wide at most.
pub fn alert_card(id: &'static str, view: Size<Pixels>) -> Stateful<Div> {
    let w = ALERT_W.min(f32::from(view.width) - 2. * MARGIN).max(0.);
    card(id, view).w(px(w))
}
