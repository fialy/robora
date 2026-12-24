//! Adapted from Quiet.md, Copyright (c) 2026 s1dashu, MIT
//!
//!
//! The system is shadcn/ui's Neutral theme on Vega's geometry: 36pt controls
//! at 8pt corners, 8pt menus over 6pt rows of 32, popovers padded 16. Popovers
//! and cards take affectUI's edge (`shadow::popover`, `shadow::frame`): one
//! 0.5pt ring and a soft drop. All corners hang off one base radius, `R`.
//!
//! Tokens only — components (button, menu, calendar …) are not ported yet.
//! Every token reads `theme::dark()` when called.
//!
//! Credits: shadcn/ui (MIT), affectUI (MIT, github.com/flohoeller/affectui).

#![allow(dead_code)]

use crate::theme::{dark, rgbaf};
use gpui::{BoxShadow, Hsla, point, px, rgb};

pub mod blink;
pub mod button;
pub mod dialog;
pub mod icons;
pub mod ink;
pub mod menu;
pub mod motion;
pub mod pace;
pub mod paced_scroll;
pub mod paper;
pub mod scroll;
pub mod shape;
pub mod studio;
pub mod text_field;
pub mod tooltip;
pub use icons::icon;

pub const CONTROL_CURSOR: gpui::CursorStyle = gpui::CursorStyle::PointingHand;

/// `cursor_control()` on anything styled: the pointer of a control.
pub trait Pointer: gpui::Styled + Sized {
    fn cursor_control(self) -> Self {
        self.cursor(CONTROL_CURSOR)
    }
}
impl<T: gpui::Styled> Pointer for T {}

/// The neutral ramp (Tailwind's neutral, which shadcn's Neutral theme is built from).
pub mod neutral {
    pub const N0: u32 = 0xffffff;
    pub const N50: u32 = 0xfafafa;
    pub const N100: u32 = 0xf5f5f5;
    pub const N200: u32 = 0xe5e5e5;
    pub const N300: u32 = 0xd4d4d4;
    pub const N400: u32 = 0xa1a1a1;
    pub const N500: u32 = 0x737373;
    pub const N600: u32 = 0x525252;
    pub const N700: u32 = 0x404040;
    pub const N800: u32 = 0x262626;
    pub const N900: u32 = 0x171717;
    pub const N950: u32 = 0x0a0a0a;
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}
/// `light` in the light look, `dark` in the dark one.
fn pick(light: u32, dark_v: u32) -> Hsla {
    hex(if dark() { dark_v } else { light })
}
/// `b` over `a` at `t` (0 is `a`), mixed in sRGB as the token table's
/// hexes were; opaque.
/// A toast's ground: the field colour (`color::toast_surface`) with a
/// hairline, no shadow, as the note's save and sync notices have it. Every
/// toast and the mic's pill stand on it (one toast look; coordination,
/// 2026-12-23).
pub fn toast_ground<E: gpui::Styled>(e: E) -> E {
    e.bg(color::toast_surface()).border_1().border_color(color::border())
}

/// A toast: its ground, 12 by 8 inside, corners 8 (`shape::toast_r`), UI
/// text.
pub fn toast<E: gpui::Styled>(e: E) -> E {
    toast_ground(e).px(px(12.)).py(px(8.)).rounded(px(shape::toast_r())).text_size(px(shape::ui_text())).text_color(color::foreground())
}

pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let m = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: 1. }.into()
}
/// `c / a` in Tailwind: the colour at an opacity.
pub fn alpha(mut h: Hsla, a: f32) -> Hsla {
    h.a *= a;
    h
}

/// Semantic colours: shadcn's theme variables (Neutral).
///
/// Our dark page is lighter than shadcn's (0x1c1c1c) and the sidebar lighter
/// still (`theme::window_surface`), so popovers/cards sit above both
/// (#2c2c2e) and `accent` on them follows (#3a3a3c).
pub mod color {
    use super::{alpha, dark, hex, mix, neutral::*, pick};
    use crate::theme::Theme;
    use gpui::Hsla;

    /// Paper, Studio and Ink carry the brand's level-b accents and the
    /// table's newer tokens; Classic keeps the look from before.
    fn branded() -> bool {
        crate::theme::theme() != Theme::Default
    }

    pub fn foreground() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Text) {
            return c;
        }
        pick(N950, N50)
    }
    /// The page under everything — the note's own ground.
    /// The page (the note column): white; dark #1c1c1c, the deepest layer.
    pub fn background() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Page) {
            return c;
        }
        pick(N0, 0x1c1c1c)
    }
    /// The note's body text: near-black #1f2225; dark a soft cool white
    /// (#dbe0e9), easier on long reading than `foreground`'s N50. UI
    /// labels keep `foreground`.
    pub fn page_text() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Text) {
            return c;
        }
        pick(0x1f2225, 0xdbe0e9)
    }
    /// Menus, popovers, cards: white; dark #2c2c2e, above the sidebar
    /// (#262727) so a menu over it doesn't disappear into it.
    pub fn popover() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Popover) {
            return c;
        }
        pick(N0, 0x2c2c2e)
    }
    /// The agent panel: between the note (`background()`) and the
    /// window surface, so it reads apart from both the editor and the
    /// sidebars. Light #f7f7f8, dark #222223.
    pub fn agent_surface() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Panel) {
            return c;
        }
        pick(0xf7f7f8, 0x222223)
    }
    pub fn card() -> Hsla {
        popover()
    }
    /// The app's accent: the icon's purple, as on the iPhone
    /// (`AccentColor`).
    pub const BRAND_LIGHT: u32 = 0x4b43c4;
    pub const BRAND_DARK: u32 = 0xa9a2f7;
    /// Text on the accent: white; on the light dark-mode purple, a deep
    /// one (white would be too faint).
    pub const PRIMARY_FG_LIGHT: u32 = N0;
    pub const PRIMARY_FG_DARK: u32 = 0x17142e;
    /// The accent setting (`theme::accent`); Purple is `BRAND_*`.
    pub fn brand() -> Hsla {
        let (l, d, _) = crate::theme::accent().colors();
        pick(l, d)
    }
    /// Buttons, switches, ticked to-dos, what's chosen: the accent.
    pub fn primary() -> Hsla {
        brand()
    }
    pub fn primary_foreground() -> Hsla {
        pick(PRIMARY_FG_LIGHT, crate::theme::accent().colors().2)
    }
    /// A filled text button (`button::Kind::Primary`): the accent; Ink's
    /// is its text colour, near-black (near-white in dark), whatever the
    /// accent. Switches, ticks and what's chosen stay `primary`.
    pub fn button_primary() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0x191919, 0xefefef);
        }
        primary()
    }
    pub fn button_primary_foreground() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0xffffff, 0x191919);
        }
        primary_foreground()
    }
    pub fn button_primary_hover() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0x3c3c3c, 0xd7d7d7);
        }
        primary_hover()
    }
    /// Send and Stop in the AI panel: the accent; Ink's are Robora's own
    /// Purpleheart (`docs/design/brand.md`), whatever the accent.
    pub fn signature() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0x7a2d5c, 0xe6a3cc);
        }
        primary()
    }
    pub fn signature_foreground() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0xffffff, 0x1a120d);
        }
        primary_foreground()
    }
    pub fn signature_hover() -> Hsla {
        alpha(signature(), 0.8)
    }
    /// Selected text's fill: the accent, faint (25% in the brand themes).
    pub fn selection() -> Hsla {
        if branded() {
            return alpha(brand(), 0.25);
        }
        alpha(brand(), if dark() { 0.30 } else { 0.18 })
    }
    /// The same over a fill already (a table's header row): a step more.
    pub fn selection_strong() -> Hsla {
        alpha(brand(), if dark() { 0.40 } else { 0.26 })
    }
    /// The text caret.
    pub fn caret() -> Hsla {
        brand()
    }
    /// Tooltips stay neutral, so they don't read as buttons. Ink's is
    /// dark in both looks (a raised grey in dark).
    pub fn tooltip() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0x0b0b0b, 0x303030);
        }
        pick(N900, N200)
    }
    pub fn tooltip_foreground() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return pick(0xffffff, 0xededed);
        }
        pick(N50, N900)
    }
    /// A tooltip's shortcut, quieter than its label. Ink's is its own
    /// label's colour (the accent's label would be navy on its dark grey).
    pub fn tooltip_key() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return tooltip_foreground().opacity(0.6);
        }
        primary_foreground().opacity(0.6)
    }
    pub fn secondary() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Selected) {
            return c;
        }
        pick(N100, N800)
    }
    pub fn secondary_foreground() -> Hsla {
        pick(N900, N50)
    }
    /// What is selected.
    pub fn muted() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Selected) {
            return c;
        }
        pick(N100, N800)
    }
    /// Captions, icons, row numbers.
    pub fn muted_foreground() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Muted) {
            return c;
        }
        pick(N500, N400)
    }
    pub fn placeholder() -> Hsla {
        muted_foreground()
    }
    /// An empty block's quiet word ("Heading 1", "List"): quieter than
    /// muted, muted at 60% on the page, opaque. Every theme follows it, as
    /// it's made from the theme's own two (coordination for the owner,
    /// 2026-12-23).
    pub fn hint() -> Hsla {
        super::mix(background(), muted_foreground(), 0.6)
    }
    /// Under the pointer; a ghost button that is on.
    /// A hovered menu row: dark #3a3a3c, a step above `popover`.
    pub fn accent() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Hover) {
            return c;
        }
        pick(N100, 0x3a3a3c)
    }
    pub fn accent_hover() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Hover) {
            return c;
        }
        if dark() {
            alpha(hex(N0), 0.06)
        } else {
            accent()
        }
    }
    pub fn accent_foreground() -> Hsla {
        pick(N900, N50)
    }
    pub fn destructive() -> Hsla {
        // In dark the brand themes' red leans orange, apart from the pink
        // accent, and takes a dark label (`destructive_fg`).
        match crate::theme::theme() {
            Theme::Paper => return pick(0xc4122b, 0xff7a59),
            Theme::Studio => return pick(0xd6000a, 0xff7a59),
            Theme::Ink => return pick(0xc83839, 0xff7a59),
            Theme::Default => {}
        }
        pick(0xe7000b, 0xff6467)
    }
    /// A filled button that deletes ("Delete" on the AI's question):
    /// deeper than `destructive` in dark, so white text on it reads
    /// (at least 4.5:1 in both).
    pub const DELETE_FILL_LIGHT: u32 = 0xe7000b;
    pub const DELETE_FILL_DARK: u32 = 0xc93a36;
    pub const DELETE_FILL_FG: u32 = 0xffffff;
    pub fn delete_fill() -> Hsla {
        pick(DELETE_FILL_LIGHT, DELETE_FILL_DARK)
    }
    pub fn delete_fill_foreground() -> Hsla {
        hex(DELETE_FILL_FG)
    }
    /// The wavy line under a misspelled word: the system's red, a touch
    /// lighter on dark ground.
    pub fn spelling() -> Hsla {
        pick(0xe5383b, 0xff5f5f)
    }
    /// A link: the accent, without an underline.
    pub fn link() -> Hsla {
        brand()
    }
    /// A link's underline: the accent at 60% over the page in the brand
    /// themes (3:1 or more, so a link doesn't rest on colour alone); the
    /// accent itself in Classic.
    pub fn link_underline() -> Hsla {
        if branded() {
            return mix(background(), brand(), 0.6);
        }
        ring()
    }
    /// Under the pointer on the page or in the header (a step off the
    /// page, where `sidebar_hover` is a step off the sidebar).
    pub fn hover_on_page() -> Hsla {
        match crate::theme::theme() {
            Theme::Paper => pick(0xe9e1d5, 0x312a25),
            Theme::Studio => pick(0xe8e8e8, 0x232323),
            Theme::Ink => pick(0xf2f2f2, 0x2a2a2a),
            Theme::Default => muted(),
        }
    }
    /// Inline code's and code blocks' ground.
    pub fn code_fill() -> Hsla {
        match crate::theme::theme() {
            Theme::Paper => pick(0xe9e1d5, 0x2f2723),
            Theme::Studio => pick(0xe8e8e8, 0x212121),
            Theme::Ink => pick(0xf2f2f2, 0x252525),
            Theme::Default => muted(),
        }
    }
    /// The label on `destructive`: dark in the brand themes' dark mode
    /// (white on the orange-red would fail).
    pub fn destructive_fg() -> Hsla {
        if branded() {
            return pick(N0, 0x1a120d);
        }
        hex(N0)
    }
    /// A quote's rule: muted at 40% over the page in the brand themes.
    pub fn quote_rule() -> Hsla {
        if branded() {
            return mix(background(), muted_foreground(), 0.4);
        }
        border()
    }
    /// A study session that's running: the accent in the brand themes
    /// (level b), green in Classic.
    pub fn study_running() -> Hsla {
        if branded() {
            return brand();
        }
        success()
    }
    /// The 2pt line on top of the active tab (level b); none in Classic.
    pub fn active_tab_line() -> Option<Hsla> {
        branded().then(brand)
    }
    /// A link to a note that doesn't exist.
    pub fn link_broken() -> Hsla {
        alpha(muted_foreground(), 0.7)
    }
    /// A block a link just opened at, briefly.
    pub fn flash() -> Hsla {
        alpha(pick(0xf5c400, 0xe0b000), if dark() { 0.25 } else { 0.3 })
    }
    /// Vim's search matches: a yellow tint under the text.
    pub fn search_match() -> Hsla {
        alpha(pick(0xf5c400, 0xe0b000), if dark() { 0.35 } else { 0.4 })
    }
    pub fn destructive_soft() -> Hsla {
        alpha(destructive(), if dark() { 0.2 } else { 0.1 })
    }
    pub fn destructive_hover() -> Hsla {
        alpha(destructive(), if dark() { 0.3 } else { 0.2 })
    }
    pub fn warning() -> Hsla {
        pick(0xfe9a00, 0xffb900)
    }
    pub fn warning_foreground() -> Hsla {
        // #bb4d00 is 4.03:1 on the Paper sidebar; #a34300 passes.
        if branded() {
            return pick(0xa34300, 0xffd230);
        }
        pick(0xbb4d00, 0xffd230)
    }
    pub fn warning_soft() -> Hsla {
        match crate::theme::theme() {
            Theme::Paper => return pick(0xf6e5cc, 0x3c2b0b),
            Theme::Studio => return pick(0xfaecd6, 0x302509),
            Theme::Ink => return pick(0xfff6e3, 0x2b2519),
            Theme::Default => {}
        }
        alpha(warning(), if dark() { 0.15 } else { 0.1 })
    }
    pub fn success() -> Hsla {
        pick(0x00a63e, 0x00c950)
    }
    pub fn success_foreground() -> Hsla {
        hex(N0)
    }
    /// The 1pt line between the AI panel and what's beside it (the right
    /// panel, and the note in the title row). Heartwood's is a step
    /// brighter than `border`, which fades on the raised AI panel.
    pub fn panel_hairline() -> Hsla {
        if crate::theme::theme() == Theme::Paper && dark() {
            return hex(0x3d332a);
        }
        border()
    }
    pub fn border() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Border) {
            return c;
        }
        if dark() {
            alpha(hex(N0), 0.10)
        } else {
            hex(N200)
        }
    }
    pub fn input() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Input) {
            return c;
        }
        if dark() {
            alpha(hex(N0), 0.15)
        } else {
            hex(N200)
        }
    }
    /// Focus rings and active edges: the accent.
    pub fn ring() -> Hsla {
        brand()
    }
    pub fn field() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Field) {
            return c;
        }
        if dark() {
            alpha(input(), 0.30)
        } else {
            hex(N0)
        }
    }
    /// A framed field's 1pt edge while it hasn't the keys: `at_rest` (the
    /// border or the input colour, as the field had it). Ink's field is a
    /// wash without an edge, so there it's clear; the 1pt stays, so the
    /// text doesn't move and the focus ring still colours it.
    pub fn field_edge(at_rest: Hsla) -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return gpui::transparent_black();
        }
        at_rest
    }
    /// The fill of a field that has none in the other themes (Settings'):
    /// Ink's wash.
    pub fn field_wash() -> Option<Hsla> {
        (crate::theme::theme() == Theme::Ink).then(field)
    }
    /// What floats over the note and must stay opaque (a toast, the find
    /// bar): the field colour; Ink's field is a wash, so its popover.
    pub fn toast_surface() -> Hsla {
        if crate::theme::theme() == Theme::Ink {
            return popover();
        }
        field()
    }
    pub fn field_hover() -> Hsla {
        if dark() {
            alpha(input(), 0.50)
        } else {
            field()
        }
    }
    pub fn muted_half() -> Hsla {
        alpha(muted(), 0.5)
    }
    pub fn primary_hover() -> Hsla {
        alpha(primary(), 0.8)
    }
    pub fn secondary_hover() -> Hsla {
        let mut h = secondary();
        h.l = h.l * 0.95 + foreground().l * 0.05;
        h
    }
    pub fn switch_off() -> Hsla {
        if dark() { alpha(input(), 0.8) } else { input() }
    }
    pub fn disabled() -> Hsla {
        alpha(muted_foreground(), 0.5)
    }
    pub fn overlay() -> Hsla {
        crate::theme::rgbaf(0, 0, 0, 0.1)
    }
    /// The dimming behind a modal (the ⌘K search): black at 55%, in both
    /// looks.
    pub fn scrim() -> Hsla {
        crate::theme::rgbaf(0, 0, 0, 0.55)
    }

    // ---- sidebar surface tokens (ported from quiet-md/src/theme.rs:485–503)
    //
    // Rows paint over the sidebar's own background (`crate::theme::window_surface`),
    // so the hover / selected tints are subtle washes on top of that rather
    // than full `muted()` blocks. All derived from N1000 with opacities that
    // read the same in light and dark.

    /// Default row text: near-black at 85% (Quiet's N900, #1f2225); dark:
    /// `foreground`, as Quiet found an 85% ink read faint on the dark ground.
    pub fn sidebar_text() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Secondary) {
            return c;
        }
        if dark() {
            foreground()
        } else {
            alpha(hex(0x1f2225), 0.85)
        }
    }
    /// Row text when selected / hovered.
    pub fn sidebar_text_on() -> Hsla {
        foreground()
    }
    /// Chevron glyph and row-button icon colour: a caption in the light;
    /// dark: `foreground`, as a thin stroke in `muted_foreground` reads
    /// too faint there (Quiet's `sidebar_chevron`).
    pub fn sidebar_chevron() -> Hsla {
        if dark() {
            foreground()
        } else {
            muted_foreground()
        }
    }
    /// Hover wash — very subtle so the drag affordance still reads louder.
    /// Dark: 5% (Quiet's 4.5% read faint on the lighter #262727 glass).
    pub fn sidebar_hover() -> Hsla {
        if let Some(c) = super::studio::get(super::studio::Tok::Hover) {
            return c;
        }
        if dark() {
            alpha(hex(N0), 0.05)
        } else {
            alpha(hex(N950), 0.045)
        }
    }
    /// Selected-row background. Dark: 8% (up from 7.2%, as the hover).
    pub fn sidebar_selected() -> Hsla {
        // The brand themes tint it with the accent (level b): 16% over the
        // sidebar, 22% in dark; its text stays AA (10.2 on Paper).
        if branded() {
            let mut side = crate::theme::window_surface();
            side.a = 1.;
            return mix(side, brand(), if dark() { 0.22 } else { 0.16 });
        }
        if let Some(c) = super::studio::get(super::studio::Tok::Selected) {
            return c;
        }
        if dark() {
            alpha(hex(N0), 0.08)
        } else {
            alpha(hex(N950), 0.072)
        }
    }
    /// Drop indicator while dragging over a row.
    pub fn sidebar_drop() -> Hsla {
        if dark() {
            alpha(hex(N0), 0.05)
        } else {
            alpha(hex(N950), 0.05)
        }
    }
    /// Highlighted drop slot (between rows).
    pub fn sidebar_drop_slot() -> Hsla {
        if dark() {
            alpha(hex(N0), 0.08)
        } else {
            alpha(hex(N950), 0.08)
        }
    }
    /// Glow left behind after a successful drop (fades over ~300ms).
    pub fn sidebar_landed() -> Hsla {
        if dark() {
            alpha(hex(N0), 0.07)
        } else {
            alpha(hex(N950), 0.07)
        }
    }
    /// Rename-field edge (border) colour when focused.
    pub fn sidebar_field_edge() -> Hsla {
        alpha(ring(), 0.60)
    }
    /// Rename-field focus ring (extra outer glow).
    pub fn sidebar_field_ring() -> Hsla {
        alpha(ring(), 0.16)
    }
}

/// Option-colour slots (0..SLOTS): fill + text pairs for tags, chips, row
/// labels. Every slot reads at least 4.5:1 (WCAG AA) on both the page and
/// a menu, verified in Quiet.md's upstream tests.
pub mod chip {
    use super::{alpha, dark, hex};
    use gpui::Hsla;

    /// (light fill, light text, dark fill, dark fill opacity, dark text)
    pub struct Chip(pub u32, pub u32, pub u32, pub f32, pub u32);
    pub const BLUE: Chip = Chip(0xbedbff, 0x193cb8, 0x162456, 0.6, 0x8ec5ff);
    pub const LIME: Chip = Chip(0xd8f999, 0x3c6300, 0x192e03, 0.6, 0x7ccf00);
    pub const YELLOW: Chip = Chip(0xfff085, 0x894b00, 0x432004, 0.6, 0xf0b100);
    pub const ORANGE: Chip = Chip(0xffd6a7, 0x9f2d00, 0x441306, 0.6, 0xff6900);
    pub const ROSE: Chip = Chip(0xffccd3, 0xa50036, 0x4d0218, 0.6, 0xff637e);
    pub const PINK: Chip = Chip(0xfccee8, 0xa3004c, 0x510424, 0.6, 0xfb64b6);
    pub const PURPLE: Chip = Chip(0xe9d4ff, 0x6e11b0, 0x3c0366, 0.6, 0xc27aff);
    pub const CYAN: Chip = Chip(0xa2f4fd, 0x005f78, 0x053345, 0.6, 0x00d3f2);
    pub const SKY: Chip = Chip(0xb8e6fe, 0x00598a, 0x052f4a, 0.6, 0x00bcff);
    pub const ALL: [&Chip; 9] = [
        &BLUE, &LIME, &YELLOW, &ORANGE, &ROSE, &PINK, &PURPLE, &CYAN, &SKY,
    ];
    pub const DEEPER: [Chip; 10] = [
        Chip(0xbacefd, 0x0c296e, 0x193cb8, 0.55, 0xbedbff),
        Chip(0xb7edb1, 0x124b0c, 0x016630, 0.55, 0xb9f8cf),
        Chip(0xf8e6ab, 0x5c3a00, 0x894b00, 0.55, 0xfff085),
        Chip(0xfed4a4, 0x6f3604, 0x9f2d00, 0.55, 0xffd6a7),
        Chip(0xfbbfbc, 0x7a1512, 0x9f0712, 0.55, 0xffc9c9),
        Chip(0xf9aed9, 0x6c0d47, 0xa3004c, 0.55, 0xfccee8),
        Chip(0xcdb2fa, 0x3a1b85, 0x5d0ec0, 0.55, 0xddd6ff),
        Chip(0xa9efe6, 0x06443c, 0x005f5a, 0.55, 0x96f7e4),
        Chip(0xb1e8fc, 0x0a4563, 0x00598a, 0.55, 0xb8e6fe),
        Chip(0xdee0e3, 0x1f2329, 0x404040, 0.8, 0xe5e5e5),
    ];
    pub const SLOTS: usize = 20;

    fn of(c: &Chip) -> (Hsla, Hsla) {
        if dark() {
            (alpha(hex(c.2), c.3), hex(c.4))
        } else {
            (hex(c.0), hex(c.1))
        }
    }
    pub fn colors(i: usize) -> (Hsla, Hsla) {
        of(ALL[i])
    }
    pub fn neutral() -> (Hsla, Hsla) {
        (
            super::color::secondary(),
            if dark() {
                super::color::muted_foreground()
            } else {
                hex(0x6b6b6b)
            },
        )
    }
    pub fn slot(slot: usize) -> (Hsla, Hsla) {
        match slot % SLOTS {
            s @ 0..9 => colors(s),
            9 => neutral(),
            s => of(&DEEPER[s - 10]),
        }
    }
}

/// A menu's width: one of three.
pub mod menu_w {
    pub const SM: f32 = 224.;
    pub const MD: f32 = 256.;
    pub const LG: f32 = 288.;
}

/// Corner radii past the `R` steps.
pub mod radius {
    pub const PILL: f32 = 999.;
}

/// Type sizes (Tailwind's text-sm / text-xs).
pub mod text {
    pub const SM: f32 = 14.;
    pub const SM_LINE: f32 = 20.;
    pub const XS: f32 = 12.;
    pub const XS_LINE: f32 = 16.;
}


/// Touch (iPhone and iPad): the HIG's 44pt targets and 17pt body text.
/// Always `false` here — no mobile build yet.
pub const fn touch() -> bool {
    false
}

/// Shadows: ladder of elevation. 0 flat (`plane`), 1 resting (`xs`, `sm`,
/// `rest`, `frame`, `sheet`), 2 lifted (`toast`), 3 floating (`popover`),
/// 4 modal (`dialog`); `sticky` apart. Heavier in dark so they still read.
pub mod shadow {
    use super::*;

    fn drop(a: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        let a = if dark() { (a * 3.).min(0.6) } else { a };
        BoxShadow {
            color: rgbaf(0, 0, 0, a),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        }
    }
    fn s(c: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow {
        BoxShadow {
            color: c,
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        }
    }
    /// affectUI's edge: a ring of `c`, `w` wide, drawn by the shadow.
    pub fn ring(c: Hsla, w: f32) -> BoxShadow {
        s(c, 0., 0., w)
    }
    /// A framed field's focus ring, outside its 1pt border in the ring
    /// colour (`text_field::ring`): a 1pt ring of the accent. Ink's is a
    /// soft glow of it, so the crisp border carries the focus.
    pub fn focus() -> Vec<BoxShadow> {
        if crate::theme::theme() == crate::theme::Theme::Ink {
            return vec![s(alpha(color::ring(), if dark() { 0.30 } else { 0.12 }), 0., 6., 1.)];
        }
        vec![ring(color::ring(), 1.)]
    }
    /// shadow-xs: fields and outline buttons.
    pub fn xs() -> Vec<BoxShadow> {
        if dark() { vec![] } else { rest() }
    }
    /// Level 1 on an opaque face.
    pub fn rest() -> Vec<BoxShadow> {
        vec![drop(0.05, 1., 2., 0.)]
    }
    /// Level 1, a loose sheet on a page.
    pub fn sheet() -> Vec<BoxShadow> {
        vec![drop(0.035, 8., 22., -2.)]
    }
    /// Level 0: the note plane's left edge over the sidebar.
    pub fn plane() -> Vec<BoxShadow> {
        let mut v = vec![drop(0.012, 0., 1., 0.), drop(0.014, 0., 6., 0.)];
        v[1].offset.x = px(-1.);
        v
    }
    /// shadow-sm: the picked segment of a segmented control.
    pub fn sm() -> Vec<BoxShadow> {
        if dark() {
            vec![]
        } else {
            vec![drop(0.1, 1., 3., 0.), drop(0.1, 1., 2., -1.)]
        }
    }
    /// A card's edge.
    pub fn frame() -> Vec<BoxShadow> {
        if dark() {
            return vec![
                ring(rgbaf(255, 255, 255, 0.12), 0.5),
                s(rgbaf(0, 0, 0, 0.4), 1., 2., 0.),
            ];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.10), 0.5),
            s(rgbaf(0, 0, 0, 0.1), 1., 1., -1.),
            s(rgbaf(0, 0, 0, 0.05), 1., 2., 0.),
        ]
    }
    /// Level 1, a card picked among cards edged at rest.
    pub fn picked() -> Vec<BoxShadow> {
        if dark() {
            return vec![
                ring(rgbaf(255, 255, 255, 0.14), 0.5),
                s(rgbaf(0, 0, 0, 0.45), 2., 6., -1.),
                s(rgbaf(0, 0, 0, 0.3), 1., 2., 0.),
            ];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.10), 0.5),
            s(rgbaf(0, 0, 0, 0.08), 2., 6., -1.),
            s(rgbaf(0, 0, 0, 0.05), 1., 2., 0.),
        ]
    }
    /// Level 3, affectUI's popover edge (menus, popovers, floating panels).
    pub fn popover() -> Vec<BoxShadow> {
        if dark() {
            return vec![
                ring(rgbaf(255, 255, 255, 0.14), 0.5),
                s(rgbaf(0, 0, 0, 0.6), 12., 32., -8.),
            ];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.08), 0.5),
            s(rgbaf(0, 0, 0, 0.14), 8., 24., -6.),
            s(rgbaf(0, 0, 0, 0.06), 2., 6., -2.),
        ]
    }
    /// A frozen column's edge over the columns scrolled under it.
    pub fn sticky() -> Vec<BoxShadow> {
        let side = |a: f32, x: f32, blur: f32, spread: f32| {
            let mut d = drop(a, 0., blur, spread);
            d.offset.x = px(x);
            d
        };
        vec![side(0.1, 1., 3., 0.), side(0.1, 1., 2., -1.)]
    }
    /// Level 4, a dialog.
    pub fn dialog() -> Vec<BoxShadow> {
        if dark() {
            return vec![
                ring(rgbaf(255, 255, 255, 0.14), 0.5),
                s(rgbaf(0, 0, 0, 0.6), 24., 48., -12.),
            ];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.08), 0.5),
            s(rgbaf(0, 0, 0, 0.18), 24., 48., -12.),
            s(rgbaf(0, 0, 0, 0.06), 4., 12., -4.),
        ]
    }
}

#[cfg(test)]
pub(crate) mod theme_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod accent_tests {
    use super::color;
    use super::neutral::N0;

    /// WCAG's contrast ratio of two colours.
    fn contrast(a: u32, b: u32) -> f32 {
        fn lum(v: u32) -> f32 {
            let ch = |s: u32| {
                let x = ((v >> s) & 0xff) as f32 / 255.;
                if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
        }
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn the_brand_is_the_iphones_purple_and_primary_is_the_brand() {
        assert_eq!((color::BRAND_LIGHT, color::BRAND_DARK), (0x4b43c4, 0xa9a2f7));
        assert_eq!(color::primary(), color::brand());
        assert_eq!(color::link(), color::brand());
        assert_eq!(color::ring(), color::brand());
    }

    #[test]
    fn white_on_the_delete_button_is_readable() {
        for fill in [color::DELETE_FILL_LIGHT, color::DELETE_FILL_DARK] {
            assert!(contrast(color::DELETE_FILL_FG, fill) >= 4.5, "{fill:06x}: {:.2}", contrast(color::DELETE_FILL_FG, fill));
        }
    }

    #[test]
    fn text_on_the_brand_and_links_on_the_page_are_readable() {
        assert!(contrast(color::PRIMARY_FG_LIGHT, color::BRAND_LIGHT) >= 4.5);
        assert!(contrast(color::PRIMARY_FG_DARK, color::BRAND_DARK) >= 4.5);
        // Links: on the page, on popovers and on the agent panel.
        for bg in [N0, 0xf7f7f8] {
            assert!(contrast(color::BRAND_LIGHT, bg) >= 4.5, "{bg:x}");
        }
        for bg in [0x1c1c1c, 0x2c2c2e, 0x222223] {
            assert!(contrast(color::BRAND_DARK, bg) >= 4.5, "{bg:x}");
        }
    }
}
