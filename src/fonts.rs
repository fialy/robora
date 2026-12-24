//! The fonts text is drawn in. The body is the system font; code (blocks
//! and inline code, in the editor and the agent panel) is SF Mono, which
//! macOS names `.AppleSystemUIFontMonospaced`, else Menlo.
//!
//! A family name GPUI can't find isn't an error: it quietly draws GPUI's
//! fallback stack instead. That's what `ui-monospace` (a CSS name, not a
//! macOS family) did: code came out in a proportional face. So the code
//! family is picked once at start, by asking which candidate really
//! resolves to itself. `LSA_DEBUG_FONTS=1` prints what each one resolves to.

use gpui::{App, Font, FontFeatures, FontStyle, FontWeight, SharedString};
use std::sync::OnceLock;

/// The body's family: the system font (San Francisco on macOS).
pub const BODY: &str = ".SystemUIFont";

/// Code families, best first.
const MONO_CANDIDATES: &[&str] = &[".AppleSystemUIFontMonospaced", "SF Mono", "Menlo"];

static MONO: OnceLock<SharedString> = OnceLock::new();

/// Serif families (the Editor settings' Serif), best first: New York,
/// which macOS names `.AppleSystemUIFontSerif` ("New York" itself
/// doesn't resolve), else Georgia.
const SERIF_CANDIDATES: &[&str] = &[".AppleSystemUIFontSerif", "Georgia"];

static SERIF: OnceLock<SharedString> = OnceLock::new();

/// The serif family picked at start (`init`); Georgia before that.
pub fn serif() -> SharedString {
    SERIF.get().cloned().unwrap_or_else(|| "Georgia".into())
}

/// The code family picked at start (`init`); Menlo before that.
pub fn mono() -> SharedString {
    MONO.get().cloned().unwrap_or_else(|| "Menlo".into())
}

fn plain(family: &str) -> Font {
    Font {
        family: SharedString::from(family.to_string()),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

/// What `family` resolves to: itself, or the family of the fallback GPUI
/// used instead (and the font id).
pub fn resolves_to(family: &str, cx: &App) -> (String, gpui::FontId) {
    let ts = cx.text_system();
    let id = ts.resolve_font(&plain(family));
    let got = ts.get_font_for_id(id).map(|f| f.family.to_string()).unwrap_or_else(|| "?".into());
    (got, id)
}

/// Pick the code family. Call once, before the first window.
pub fn init(cx: &App) {
    let debug = std::env::var_os("LSA_DEBUG_FONTS").is_some();
    if debug {
        for f in ["ui-monospace", BODY, ".AppleSystemUIFontMonospaced", "SF Mono", "Menlo", "Helvetica"] {
            let (got, id) = resolves_to(f, cx);
            eprintln!("font {f:?} resolves to {got:?} ({id:?})");
        }
    }
    let pick = MONO_CANDIDATES
        .iter()
        .find(|f| resolves_to(f, cx).0 == **f)
        .copied()
        .unwrap_or("Menlo");
    if debug {
        eprintln!("code font: {pick:?}");
    }
    let _ = MONO.set(pick.into());
    let serif = SERIF_CANDIDATES.iter().find(|f| resolves_to(f, cx).0 == **f).copied().unwrap_or("Georgia");
    if debug {
        eprintln!("serif font: {serif:?}");
    }
    let _ = SERIF.set(serif.into());
}
