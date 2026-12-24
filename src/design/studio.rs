//! The Studio theme (the Appearance settings), modelled on Claude's
//! desktop app: near-neutral greys on three surface levels, and hairlines
//! and hovers drawn as the text colour at a low opacity. Only the numbers
//! were taken (measured from its stylesheet), nothing else.
//!
//! The tokens in `design::color` (and `theme::window_surface`) that Studio
//! changes ask `get` first; with any other theme it answers `None` and
//! they keep today's colours.

use super::{alpha, hex};
use crate::theme::{Theme, dark, theme};
use gpui::Hsla;

/// The tokens Studio sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    /// The note's page.
    Page,
    /// The sidebar and title bar (surface 1), opaque.
    Surface,
    /// The AI panel (surface 1).
    Panel,
    /// Text fields (surface 2).
    Field,
    /// Menus, popovers, cards.
    Popover,
    Text,
    /// Sidebar rows.
    Secondary,
    /// Captions, section headings.
    Muted,
    Border,
    /// Field edges.
    Input,
    Hover,
    Selected,
}

/// (light, dark) for the solid ones; `None` for the ink-based ones.
fn solid(t: Tok) -> Option<(u32, u32)> {
    Some(match t {
        Tok::Page => (0xf9f9f9, 0x0b0b0b),
        Tok::Surface | Tok::Panel => (0xfcfcfc, 0x151515),
        Tok::Field => (0xffffff, 0x1a1a1a),
        Tok::Popover => (0xffffff, 0x202020),
        Tok::Text => (0x0b0b0b, 0xefefef),
        Tok::Secondary => (0x515151, 0xc2c2c2),
        Tok::Muted => (0x6b6b6b, 0x878787),
        _ => return None,
    })
}

/// Lines and washes: the text colour (white in dark) at an opacity.
fn ink(t: Tok) -> f32 {
    match (t, dark()) {
        (Tok::Border, _) => 0.10,
        (Tok::Input, _) => 0.15,
        (Tok::Hover, false) => 0.05,
        (Tok::Hover, true) => 0.075,
        (Tok::Selected, false) => 0.08,
        (Tok::Selected, true) => 0.10,
        _ => 1.,
    }
}

/// Token `t` in the theme's own table: Studio's, Paper's
/// (`design::paper`) or Ink's (`design::ink`); `None` with Classic, which
/// keeps its colours.
pub fn get(t: Tok) -> Option<Hsla> {
    match theme() {
        Theme::Studio => Some(value(t)),
        Theme::Paper => Some(super::paper::value(t)),
        Theme::Ink => Some(super::ink::value(t)),
        Theme::Default => None,
    }
}

/// Token `t`'s Studio value in the current mode.
fn value(t: Tok) -> Hsla {
    match solid(t) {
        Some((l, d)) => hex(if dark() { d } else { l }),
        None => {
            let base = if dark() { hex(0xffffff) } else { hex(0x0b0b0b) };
            alpha(base, ink(t))
        }
    }
}

/// A theme's colours for its preview card (the Appearance settings), in
/// the current mode, whichever theme is on.
pub struct Swatch {
    pub page: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
    /// Inline code's ground.
    pub code: Hsla,
}

pub fn swatch(t: Theme) -> Swatch {
    use super::neutral::*;
    let pick = |l: u32, d: u32| hex(if dark() { d } else { l });
    match t {
        // Today's colours (as `design::color` has them; pinned by its test).
        Theme::Default => Swatch {
            page: pick(N0, 0x1c1c1c),
            text: pick(0x1f2225, 0xdbe0e9),
            muted: pick(N500, N400),
            border: if dark() { alpha(hex(N0), 0.10) } else { hex(N200) },
            code: pick(N100, N800),
        },
        Theme::Paper => Swatch {
            page: super::paper::value(Tok::Page),
            text: super::paper::value(Tok::Text),
            muted: super::paper::value(Tok::Muted),
            border: super::paper::value(Tok::Border),
            code: super::paper::value(Tok::Selected),
        },
        Theme::Ink => Swatch {
            page: super::ink::value(Tok::Page),
            text: super::ink::value(Tok::Text),
            muted: super::ink::value(Tok::Muted),
            border: super::ink::value(Tok::Border),
            code: super::ink::value(Tok::Selected),
        },
        Theme::Studio => Swatch {
            page: value(Tok::Page),
            text: value(Tok::Text),
            muted: value(Tok::Muted),
            border: value(Tok::Border),
            code: value(Tok::Selected),
        },
    }
}
