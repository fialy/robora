//! The Ink theme: a neutral look, white pages (charcoal in dark) with
//! lines and washes drawn as ink (black, white in dark) at a low opacity.
//! The values and the choices behind them are in
//! `docs/design/ink-style-study.md`; the
//! table with each one's contrast is `docs/design/colour-tokens.md`.
//!
//! It answers for the same tokens as Studio (`studio::get` asks here when
//! Ink is on). Its other tokens (the destructive red, code's fill, …) are
//! in `design::color`. The accent stays the person's own.

use super::studio::Tok;
use super::{alpha, hex};
use crate::theme::dark;
use gpui::Hsla;

/// (light, dark) for the solid ones; `None` for the ink-based ones.
fn solid(t: Tok) -> Option<(u32, u32)> {
    Some(match t {
        Tok::Page => (0xffffff, 0x191919),
        Tok::Surface => (0xfafafa, 0x1f1f1f),
        // In light the AI panel is the page's white, set apart by its
        // hairline (`color::panel_hairline`).
        Tok::Panel => (0xffffff, 0x1f1f1f),
        Tok::Popover => (0xffffff, 0x303030),
        Tok::Text => (0x191919, 0xefefef),
        Tok::Secondary => (0x515151, 0xc2c2c2),
        Tok::Muted => (0x666666, 0x9c9c9c),
        _ => return None,
    })
}

/// (light, dark) opacity of the ink for lines and washes.
fn ink(t: Tok) -> (f32, f32) {
    match t {
        // 10% in dark: an outlined button's and a toast's only edge.
        Tok::Border => (0.08, 0.10),
        // A field is a wash with no edge at rest (`color::field_edge`).
        Tok::Field => (0.05, 0.05),
        // The switch's track.
        Tok::Input => (0.20, 0.20),
        Tok::Hover => (0.05, 0.075),
        Tok::Selected => (0.10, 0.15),
        _ => (1., 1.),
    }
}

/// Token `t` in Ink, in the current mode.
pub fn value(t: Tok) -> Hsla {
    match solid(t) {
        Some((l, d)) => hex(if dark() { d } else { l }),
        None => {
            let (l, d) = ink(t);
            if dark() { alpha(hex(0xffffff), d) } else { alpha(hex(0x000000), l) }
        }
    }
}
