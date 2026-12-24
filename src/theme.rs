//! Window surface and look tokens. The design system in `crate::design`
//! builds on `dark()` and `rgbaf()` here.
//!
//! Layers, deepest first: the page (`color::background`, opaque), the
//! window/sidebar (`window_surface`, glass on macOS), then popovers and
//! menus (`color::popover`), which must stay above the sidebar.

use gpui::{Hsla, Rgba, Window, WindowAppearance, WindowBackgroundAppearance};
use std::sync::atomic::{AtomicBool, Ordering};

/// Current look. Set from the system (or the `appearance` override) by
/// `sync_dark` before the first frame and whenever the system changes.
static DARK: AtomicBool = AtomicBool::new(true);

/// Whether the window sits on blurred glass: macOS only (Linux and Windows
/// stay opaque).
pub fn glass() -> bool {
    cfg!(target_os = "macos")
}

/// Blurred on macOS, so the desktop tints the sidebar; opaque elsewhere.
pub fn window_background() -> WindowBackgroundAppearance {
    if glass() {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

/// The app's look (the Appearance settings): Paper (Heartwood in dark) is
/// the brand's, new libraries start in it (`design::paper`); Studio is
/// modelled on Claude's desktop app (`design::studio`); Default, shown as
/// "Classic", is the look before the brand; Ink is the neutral one, white
/// pages (charcoal in dark) with lines and washes in faint ink
/// (`design::ink`). A library that never saved a theme reads as Default, so
/// it looks as it always did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Default,
    Studio,
    Paper,
    Ink,
}

/// The accent: links, buttons, switches, the caret, selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Purple,
    /// The brand's (owner, 2026-12-20): new libraries start with it.
    Purpleheart,
    Blue,
    Teal,
    Green,
    Amber,
    Rose,
    Graphite,
    Clay,
}

impl Accent {
    pub const ALL: [Accent; 9] =
        [Accent::Purpleheart, Accent::Purple, Accent::Blue, Accent::Teal, Accent::Green, Accent::Amber, Accent::Rose, Accent::Graphite, Accent::Clay];

    /// (light, dark, text on it in dark). Each is 4.5:1 as link text on
    /// the pages and as a button's ground (white text on the light one).
    pub fn colors(self) -> (u32, u32, u32) {
        match self {
            Accent::Purple => (0x4b43c4, 0xa9a2f7, 0x17142e),
            // Heartwood's page colour as the label in dark, never white.
            Accent::Purpleheart => (0x7a2d5c, 0xe6a3cc, 0x1a120d),
            Accent::Blue => (0x1f62c9, 0x84b9f3, 0x0b1a2e),
            Accent::Teal => (0x0b6e6e, 0x5fd0c9, 0x062221),
            Accent::Green => (0x237a2f, 0x7fd18a, 0x0b2210),
            Accent::Amber => (0x965000, 0xf3b649, 0x2a1800),
            Accent::Rose => (0xb4234d, 0xf590ad, 0x2e0b16),
            Accent::Graphite => (0x444a52, 0xc2c6cc, 0x15171a),
            // Claude's clay (#d97757), darkened until link text reads.
            Accent::Clay => (0xb4532f, 0xe39272, 0x2a120a),
        }
    }
}

thread_local! {
    static THEME: std::cell::Cell<Theme> = const { std::cell::Cell::new(Theme::Default) };
    static ACCENT: std::cell::Cell<Accent> = const { std::cell::Cell::new(Accent::Purple) };
}

pub fn theme() -> Theme {
    THEME.with(|t| t.get())
}

pub fn set_theme(t: Theme) {
    THEME.with(|c| c.set(t));
}

pub fn accent() -> Accent {
    ACCENT.with(|a| a.get())
}

pub fn set_accent(a: Accent) {
    ACCENT.with(|c| c.set(a));
}

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// Switch the look; true when it changed.
pub fn set_dark(v: bool) -> bool {
    DARK.swap(v, Ordering::Relaxed) != v
}

/// Draw light or dark as the `appearance` meta (`system` / `light` /
/// `dark`, default `system`) and the window's appearance say. True when the
/// look changed.
pub fn sync_dark(window: &Window) -> bool {
    let pref = crate::persistence::read_meta("appearance");
    let on = match pref.as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    set_dark(on)
}

/// A literal colour, never adapted (shadows, scrims, glyphs over images).
pub fn rgbaf(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a,
    }
    .into()
}

/// Window/sidebar surface, light: a cool light grey (Quiet's window).
const WINDOW_LIGHT: u32 = 0xeff0f1;
/// Window/sidebar surface, dark: a step above the #1c1c1c page.
const WINDOW_DARK: u32 = 0x262727;
/// The window surface's opacity on glass: the desktop tints it slightly.
const GLASS_ALPHA: f32 = 0.84;

/// The surface the sidebar and title bar sit on (the window's own
/// background), a step away from the page (`design::color::background()`)
/// so the two read as separate planes. On macOS it's 84% over the blurred
/// desktop; elsewhere opaque.
pub fn window_surface() -> Hsla {
    if let Some(c) = crate::design::studio::get(crate::design::studio::Tok::Surface) {
        return c;
    }
    let mut c: Hsla = gpui::rgb(if dark() { WINDOW_DARK } else { WINDOW_LIGHT }).into();
    if glass() {
        c.a = GLASS_ALPHA;
    }
    c
}

/// The title row's ground over the note (the tabs or the breadcrumb).
/// `None`: nothing is painted and the window surface shows, glass
/// included, as in Classic, Studio and Paper. Ink's is the page, so the
/// row joins the note under it and only the sidebar keeps the surface.
pub fn title_surface() -> Option<Hsla> {
    (theme() == Theme::Ink).then(crate::design::color::background)
}
