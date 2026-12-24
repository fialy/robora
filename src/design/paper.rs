//! The Paper theme (Heartwood in dark), the brand's look (owner,
//! 2026-12-20). Every value is from `docs/design/colour-tokens.md`, which
//! gives each one's contrast.
//!
//! It answers for the same tokens as Studio (`studio::get` asks here when
//! Paper is on). The tokens only the brand themes have (the link's
//! underline, code's fill, …) are in `design::color`.

use super::hex;
use super::studio::Tok;
use crate::theme::dark;
use gpui::Hsla;

/// (light, dark) for each token.
fn pair(t: Tok) -> (u32, u32) {
    match t {
        Tok::Page => (0xf7f0e4, 0x1a120d),
        Tok::Surface => (0xefe5d3, 0x22180f),
        // The AI panel: in dark a step up from the right panel's surface,
        // so the two read apart (owner, 2026-12-20). Paper's waits.
        Tok::Panel => (0xefe5d3, 0x2a2119),
        Tok::Field | Tok::Popover => (0xfbf7ef, 0x241a12),
        Tok::Text | Tok::Secondary => (0x2a1d14, 0xefe4d6),
        Tok::Muted => (0x6f6054, 0x9c8b7c),
        Tok::Border | Tok::Input => (0xded7cb, 0x352e2a),
        Tok::Hover => (0xe1d7c6, 0x382f27),
        // What is selected in the page (and code's ground): a neutral
        // step. The selected sidebar row is tinted (`color::sidebar_selected`).
        Tok::Selected => (0xe9e1d5, 0x2f2723),
    }
}

/// Token `t` in Paper, in the current mode.
pub fn value(t: Tok) -> Hsla {
    let (l, d) = pair(t);
    hex(if dark() { d } else { l })
}
