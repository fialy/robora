//! Themes and accents (the Appearance settings): Default keeps today's
//! colours exactly; Studio reads its table; every accent stays readable.

use super::{alpha, color, hex};
use crate::theme::{self, Accent, Theme};

/// WCAG's contrast ratio of two colours.
pub(crate) fn contrast(a: u32, b: u32) -> f32 {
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

/// Light and dark is one global (the theme and accent are per thread), and
/// tests run side by side: every test here that switches it holds this.
static LOOK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn hold_look() -> std::sync::MutexGuard<'static, ()> {
    LOOK.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn default_keeps_todays_colours_and_studio_reads_its_table() {
    let _look = hold_look();
    let was = theme::dark();
    theme::set_accent(Accent::Purple);
    for dark in [false, true] {
        theme::set_dark(dark);
        theme::set_theme(Theme::Default);
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        assert_eq!(color::background(), pick(0xffffff, 0x1c1c1c));
        assert_eq!(color::foreground(), pick(0x0a0a0a, 0xfafafa));
        assert_eq!(color::page_text(), pick(0x1f2225, 0xdbe0e9));
        assert_eq!(color::popover(), pick(0xffffff, 0x2c2c2e));
        assert_eq!(color::agent_surface(), pick(0xf7f7f8, 0x222223));
        assert_eq!(color::muted(), pick(0xf5f5f5, 0x262626));
        assert_eq!(color::muted_foreground(), pick(0x737373, 0xa1a1a1));
        assert_eq!(color::accent(), pick(0xf5f5f5, 0x3a3a3c));
        let border = if dark { alpha(hex(0xffffff), 0.10) } else { hex(0xe5e5e5) };
        assert_eq!(color::border(), border);
        let mut surface = pick(0xeff0f1, 0x262727);
        if theme::glass() {
            surface.a = 0.84;
        }
        assert_eq!(theme::window_surface(), surface);
        assert_eq!(color::brand(), pick(0x4b43c4, 0xa9a2f7));

        theme::set_theme(Theme::Studio);
        let text = if dark { 0xefefef } else { 0x0b0b0b };
        let ink = if dark { hex(0xffffff) } else { hex(text) };
        assert_eq!(color::background(), pick(0xf9f9f9, 0x0b0b0b));
        assert_eq!(theme::window_surface(), pick(0xfcfcfc, 0x151515), "opaque, no glass");
        assert_eq!(color::agent_surface(), pick(0xfcfcfc, 0x151515));
        assert_eq!(color::field(), pick(0xffffff, 0x1a1a1a));
        assert_eq!(color::popover(), pick(0xffffff, 0x202020));
        assert_eq!(color::foreground(), hex(text));
        assert_eq!(color::page_text(), hex(text));
        assert_eq!(color::sidebar_text(), pick(0x515151, 0xc2c2c2));
        assert_eq!(color::muted_foreground(), pick(0x6b6b6b, 0x878787));
        assert_eq!(color::border(), alpha(ink, 0.10));
        assert_eq!(color::input(), alpha(ink, 0.15));
        let hover = alpha(ink, if dark { 0.075 } else { 0.05 });
        assert_eq!((color::accent(), color::accent_hover(), color::sidebar_hover()), (hover, hover, hover));
        let selected = alpha(ink, if dark { 0.10 } else { 0.08 });
        assert_eq!((color::muted(), color::secondary()), (selected, selected));
        // The selected sidebar row is tinted with the accent (level b), as
        // the token table has it with Purpleheart.
        theme::set_accent(Accent::Purpleheart);
        near(color::sidebar_selected(), pick(0xe7dbe2, 0x43343d));
        near(color::link_underline(), pick(0xad7f9b, 0x8e667f));
        assert_eq!((color::hover_on_page(), color::code_fill()), (pick(0xe8e8e8, 0x232323), pick(0xe8e8e8, 0x212121)));
        assert_eq!((color::destructive(), color::warning_foreground()), (pick(0xd6000a, 0xff7a59), pick(0xa34300, 0xffd230)));
        assert_eq!(color::warning_soft(), pick(0xfaecd6, 0x302509));
        theme::set_accent(Accent::Purple);
        assert_eq!(color::brand(), pick(0x4b43c4, 0xa9a2f7), "Studio uses the accent setting");

        // The accent is the brand: links, buttons, rings.
        theme::set_accent(Accent::Teal);
        let (l, d, on) = Accent::Teal.colors();
        assert_eq!((color::brand(), color::link(), color::primary(), color::ring()), (pick(l, d), pick(l, d), pick(l, d), pick(l, d)));
        assert_eq!(color::primary_foreground(), pick(0xffffff, on));
        theme::set_accent(Accent::Purple);
    }
    theme::set_theme(Theme::Default);
    theme::set_dark(was);
}

#[test]
fn every_accent_is_readable_as_links_and_as_buttons() {
    for a in Accent::ALL {
        let (light, dark, on_dark) = a.colors();
        for page in [0xffffff, 0xf9f9f9, 0xf7f7f8, 0xfafafa] {
            assert!(contrast(light, page) >= 4.5, "{a:?} on {page:06x}: {:.2}", contrast(light, page));
        }
        for page in [0x1c1c1c, 0x0b0b0b, 0x2c2c2e, 0x202020, 0x222223, 0x151515, 0x191919, 0x1f1f1f, 0x303030] {
            assert!(contrast(dark, page) >= 4.5, "{a:?} on {page:06x}: {:.2}", contrast(dark, page));
        }
        assert!(contrast(0xffffff, light) >= 4.5, "white on {a:?}");
        assert!(contrast(on_dark, dark) >= 4.5, "text on {a:?} in dark");
    }
}

#[test]
fn purple_is_the_default_accent_and_clay_is_darkened_to_be_readable() {
    assert_eq!(Accent::default(), Accent::Purple);
    assert_eq!(Accent::Purple.colors(), (0x4b43c4, 0xa9a2f7, 0x17142e));
    assert_ne!(Accent::Clay.colors().0, 0xd97757, "the brand clay is too light for link text");
    assert_eq!(Theme::default(), Theme::Default);
}

/// Paper and Heartwood dark: exactly the table's values
/// (`docs/design/colour-tokens.md`), Purpleheart the accent.
#[test]
fn paper_and_heartwood_read_the_token_table() {
    let _look = hold_look();
    let was = theme::dark();
    theme::set_theme(Theme::Paper);
    theme::set_accent(Accent::Purpleheart);
    for dark in [false, true] {
        theme::set_dark(dark);
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        assert_eq!(color::background(), pick(0xf7f0e4, 0x1a120d), "page");
        assert_eq!(theme::window_surface(), pick(0xefe5d3, 0x22180f), "sidebar, opaque");
        // The AI panel a step up from the right panel in Heartwood, with a
        // hairline between them (owner, 2026-12-20); Paper waits.
        assert_eq!(color::agent_surface(), pick(0xefe5d3, 0x2a2119), "the AI panel, raised in dark");
        assert_eq!(color::panel_hairline(), pick(0xded7cb, 0x3d332a), "between the panels");
        assert_eq!(color::foreground(), pick(0x2a1d14, 0xefe4d6));
        assert_eq!(color::page_text(), pick(0x2a1d14, 0xefe4d6));
        assert_eq!(color::muted_foreground(), pick(0x6f6054, 0x9c8b7c));
        assert_eq!(color::border(), pick(0xded7cb, 0x352e2a));
        assert_eq!(color::sidebar_hover(), pick(0xe1d7c6, 0x382f27));
        assert_eq!(color::hover_on_page(), pick(0xe9e1d5, 0x312a25));
        assert_eq!(color::popover(), pick(0xfbf7ef, 0x241a12));
        assert_eq!(color::code_fill(), pick(0xe9e1d5, 0x2f2723));
        assert_eq!(color::brand(), pick(0x7a2d5c, 0xe6a3cc));
        assert_eq!(color::primary_foreground(), pick(0xffffff, 0x1a120d), "a dark label in dark");
        assert_eq!(color::destructive(), pick(0xc4122b, 0xff7a59));
        assert_eq!(color::destructive_fg(), pick(0xffffff, 0x1a120d));
        assert_eq!(color::warning_foreground(), pick(0xa34300, 0xffd230));
        assert_eq!(color::warning_soft(), pick(0xf6e5cc, 0x3c2b0b));
        // Mixed from the accent, so another accent follows: within a step
        // of the table's hexes.
        near(color::link_underline(), pick(0xac7b92, 0x946980));
        near(color::sidebar_selected(), pick(0xdcc8c0, 0x4d3739));
        near(color::quote_rule(), pick(0xc1b6aa, 0x4e4239));
    }
    theme::set_theme(Theme::Default);
    theme::set_accent(Accent::Purple);
    theme::set_dark(was);
}

/// Ink, light and dark: exactly the table's values
/// (`docs/design/colour-tokens.md`); its lines and washes are ink (black,
/// white in dark) at an opacity. The accent stays the person's own.
#[test]
fn ink_reads_its_table() {
    let _look = hold_look();
    let was = theme::dark();
    theme::set_theme(Theme::Ink);
    theme::set_accent(Accent::Blue);
    for dark in [false, true] {
        theme::set_dark(dark);
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        let ink = |l: f32, d: f32| alpha(pick(0x000000, 0xffffff), if dark { d } else { l });
        assert_eq!(color::background(), pick(0xffffff, 0x191919), "page");
        assert_eq!(theme::window_surface(), pick(0xfafafa, 0x1f1f1f), "sidebar, opaque");
        assert_eq!(color::agent_surface(), pick(0xffffff, 0x1f1f1f), "the AI panel");
        assert_eq!(color::field(), ink(0.05, 0.05), "a wash");
        assert_eq!(color::popover(), pick(0xffffff, 0x303030));
        assert_eq!((color::foreground(), color::page_text()), (pick(0x191919, 0xefefef), pick(0x191919, 0xefefef)));
        assert_eq!(color::sidebar_text(), pick(0x515151, 0xc2c2c2));
        assert_eq!(color::muted_foreground(), pick(0x666666, 0x9c9c9c));
        assert_eq!(color::border(), ink(0.08, 0.10));
        assert_eq!(color::panel_hairline(), ink(0.08, 0.10));
        assert_eq!(color::input(), ink(0.20, 0.20));
        let hover = ink(0.05, 0.075);
        assert_eq!((color::accent(), color::accent_hover(), color::sidebar_hover()), (hover, hover, hover));
        let selected = ink(0.10, 0.15);
        assert_eq!((color::muted(), color::secondary()), (selected, selected));
        assert_eq!((color::destructive(), color::destructive_fg()), (pick(0xc83839, 0xff7a59), pick(0xffffff, 0x1a120d)));
        assert_eq!((color::hover_on_page(), color::code_fill()), (pick(0xf2f2f2, 0x2a2a2a), pick(0xf2f2f2, 0x252525)));
        assert_eq!((color::warning_foreground(), color::warning_soft()), (pick(0xa34300, 0xffd230), pick(0xfff6e3, 0x2b2519)));
        // The accent is the setting's, and tints the selected sidebar row.
        assert_eq!(color::brand(), pick(0x1f62c9, 0x84b9f3));
        near(color::sidebar_selected(), pick(0xd7e2f2, 0x35414e));
        assert_eq!(color::active_tab_line(), Some(color::brand()));
    }
    theme::set_theme(Theme::Default);
    theme::set_accent(Accent::Purple);
    theme::set_dark(was);
}

/// `a` within one step per channel of `b` (rounding in the mix).
fn near(a: gpui::Hsla, b: gpui::Hsla) {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    for (x, y) in [(a.r, b.r), (a.g, b.g), (a.b, b.b)] {
        assert!((x - y).abs() <= 1.5 / 255., "{a:?} vs {b:?}");
    }
}

/// AA for every theme with Purpleheart: text and muted on the page and
/// the sidebar, the accent as a link and under its label, the
/// destructive label, the warning on the sidebar, and the link's
/// underline at 3:1. Ink once more with Blue, the accent it's made for
/// (its underline on white is under 3:1 with Blue, as Studio's is, so
/// that row is Purpleheart's only).
#[test]
fn every_theme_with_purpleheart_passes_aa() {
    let _look = hold_look();
    let was = theme::dark();
    let rgb = |c: gpui::Hsla| {
        let c = gpui::Rgba::from(c);
        ((c.r * 255.).round() as u32) << 16 | ((c.g * 255.).round() as u32) << 8 | (c.b * 255.).round() as u32
    };
    for (t, a) in [(Theme::Paper, Accent::Purpleheart), (Theme::Studio, Accent::Purpleheart), (Theme::Ink, Accent::Purpleheart), (Theme::Ink, Accent::Blue)] {
        theme::set_theme(t);
        theme::set_accent(a);
        for dark in [false, true] {
            theme::set_dark(dark);
            let mut side = theme::window_surface();
            side.a = 1.;
            let (page, side) = (rgb(color::background()), rgb(side));
            let checks = [
                ("text", rgb(color::page_text()), page, 4.5),
                ("muted on the sidebar", rgb(color::muted_foreground()), side, 4.5),
                ("link", rgb(color::link()), page, 4.5),
                ("accent label", rgb(color::primary_foreground()), rgb(color::primary()), 4.5),
                ("destructive label", rgb(color::destructive_fg()), rgb(color::destructive()), 4.5),
                ("warning on the sidebar", rgb(color::warning_foreground()), side, 4.5),
                ("link underline", rgb(color::link_underline()), page, 3.),
            ];
            for (what, fg, bg, min) in checks {
                if what == "link underline" && a != Accent::Purpleheart {
                    continue;
                }
                let c = contrast(fg, bg);
                assert!(c >= min, "{t:?} {a:?} dark={dark}: {what} {fg:06x} on {bg:06x} is {c:.2}");
            }
        }
    }
    theme::set_theme(Theme::Default);
    theme::set_accent(Accent::Purple);
    theme::set_dark(was);
}

#[test]
fn the_themes_are_paper_studio_ink_and_classic() {
    assert_eq!(Theme::ALL, [Theme::Paper, Theme::Studio, Theme::Ink, Theme::Default]);
    assert_eq!((Theme::Ink.label(), Theme::Ink.to_meta()), ("Ink", "ink"));
    assert_eq!(Theme::from_meta(Some("ink")), Theme::Ink);
    assert_eq!(Theme::Default.label(), "Classic", "the old look, by a name that isn't the default's");
    assert_eq!(Theme::Default.to_meta(), "default", "saved choices still read the same");
    assert_eq!(Theme::from_meta(Some("paper")), Theme::Paper);
    assert_eq!(Accent::Purpleheart.colors(), (0x7a2d5c, 0xe6a3cc, 0x1a120d));
    assert_eq!(Accent::from_meta(Some("purpleheart")), Accent::Purpleheart);
    assert_eq!(Accent::ALL[0], Accent::Purpleheart, "first in the picker");
}

/// Each of the three themes from before, light and dark, with every
/// accent: for the tests that show a token added for Ink left them as
/// they were. Holds the look and puts everything back.
fn in_each_theme_from_before(check: impl Fn(&str)) {
    let _look = hold_look();
    let was = theme::dark();
    for t in [Theme::Default, Theme::Studio, Theme::Paper] {
        for dark in [false, true] {
            for a in Accent::ALL {
                theme::set_theme(t);
                theme::set_dark(dark);
                theme::set_accent(a);
                check(&format!("{t:?} dark={dark} {a:?}"));
            }
        }
    }
    theme::set_theme(Theme::Default);
    theme::set_accent(Accent::Purple);
    theme::set_dark(was);
}

/// Light and dark with Ink on, then everything put back.
fn in_ink(check: impl Fn(bool)) {
    let _look = hold_look();
    let was = theme::dark();
    theme::set_theme(Theme::Ink);
    for dark in [false, true] {
        theme::set_dark(dark);
        check(dark);
    }
    theme::set_theme(Theme::Default);
    theme::set_accent(Accent::Purple);
    theme::set_dark(was);
}

/// B(iv): tooltips keep their colours in the themes from before; Ink's
/// are its own, and its shortcut is its label's colour at 60%.
#[test]
fn tooltips_are_as_before_and_ink_has_its_own() {
    in_each_theme_from_before(|at| {
        let pick = |l: u32, d: u32| hex(if theme::dark() { d } else { l });
        assert_eq!((color::tooltip(), color::tooltip_foreground()), (pick(0x171717, 0xe5e5e5), pick(0xfafafa, 0x171717)), "{at}");
        assert_eq!(color::tooltip_key(), color::primary_foreground().opacity(0.6), "{at}");
    });
    in_ink(|dark| {
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        assert_eq!((color::tooltip(), color::tooltip_foreground()), (pick(0x0b0b0b, 0x303030), pick(0xffffff, 0xededed)));
        assert_eq!(color::tooltip_key(), color::tooltip_foreground().opacity(0.6));
    });
}

/// B(i-a): a filled button is the accent in the themes from before,
/// whatever the accent; Ink's is near-black (near-white in dark) with
/// every accent, and its switches and ticks stay the accent.
#[test]
fn the_primary_button_is_the_accent_as_before_and_inks_is_near_black() {
    in_each_theme_from_before(|at| {
        assert_eq!(color::button_primary(), color::primary(), "{at}");
        assert_eq!(color::button_primary_foreground(), color::primary_foreground(), "{at}");
        assert_eq!(color::button_primary_hover(), color::primary_hover(), "{at}");
    });
    in_ink(|dark| {
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        for a in Accent::ALL {
            theme::set_accent(a);
            assert_eq!(color::button_primary(), pick(0x191919, 0xefefef), "{a:?}");
            assert_eq!(color::button_primary_foreground(), pick(0xffffff, 0x191919), "{a:?}");
            assert_eq!(color::button_primary_hover(), pick(0x3c3c3c, 0xd7d7d7), "{a:?}");
            assert_eq!(color::primary(), color::brand(), "{a:?}: switches and ticks");
        }
    });
}

/// B(iii): a field keeps its edge and its fill in the themes from
/// before, and a toast stands on the field colour; Ink's field is a wash
/// with a clear edge, and what floats stands on its opaque popover.
#[test]
fn fields_keep_their_edge_and_inks_are_a_wash() {
    in_each_theme_from_before(|at| {
        for edge in [color::border(), color::input()] {
            assert_eq!(color::field_edge(edge), edge, "{at}");
        }
        assert_eq!(color::field_wash(), None, "{at}");
        assert_eq!(color::toast_surface(), color::field(), "{at}");
    });
    in_ink(|dark| {
        assert_eq!(color::field_edge(color::border()).a, 0., "no edge at rest");
        assert_eq!(color::field_wash(), Some(color::field()));
        assert_eq!(color::field(), alpha(hex(if dark { 0xffffff } else { 0x000000 }), 0.05));
        assert_eq!(color::toast_surface(), color::popover());
        assert_eq!(color::toast_surface().a, 1., "opaque over the note");
    });
}

/// B(v): the focus ring outside a field's border is the 1pt ring of the
/// accent in the themes from before; Ink's is one soft glow of it.
#[test]
fn the_focus_ring_is_as_before_and_inks_is_a_glow() {
    use super::shadow;
    in_each_theme_from_before(|at| {
        assert_eq!(shadow::focus(), vec![shadow::ring(color::ring(), 1.)], "{at}");
    });
    in_ink(|dark| {
        for a in Accent::ALL {
            theme::set_accent(a);
            let glow = shadow::focus();
            assert_eq!(glow.len(), 1, "{a:?}");
            assert_eq!(glow[0].color, alpha(color::ring(), if dark { 0.30 } else { 0.12 }), "{a:?}");
            assert_eq!((glow[0].blur_radius, glow[0].spread_radius, glow[0].inset), (gpui::px(6.), gpui::px(1.), false));
            assert_eq!(glow[0].offset, gpui::point(gpui::px(0.), gpui::px(0.)));
        }
    });
}

/// B(ii): the title row over the note paints nothing in the themes from
/// before (the window surface shows, glass included); Ink's is the page.
#[test]
fn the_title_row_is_unpainted_as_before_and_inks_is_the_page() {
    in_each_theme_from_before(|at| assert_eq!(theme::title_surface(), None, "{at}"));
    in_ink(|_| {
        assert_eq!(theme::title_surface(), Some(color::background()));
        assert_ne!(theme::title_surface(), Some(theme::window_surface()), "the sidebar keeps the surface");
    });
}

/// B(i-b): Send and Stop are the accent in the themes from before,
/// whatever the accent; Ink's are Robora's own Purpleheart with every
/// accent, never the study's clay.
#[test]
fn send_and_stop_are_the_accent_as_before_and_inks_are_purpleheart() {
    in_each_theme_from_before(|at| {
        assert_eq!(color::signature(), color::primary(), "{at}");
        assert_eq!(color::signature_foreground(), color::primary_foreground(), "{at}");
        assert_eq!(color::signature_hover(), color::primary_hover(), "{at}");
    });
    in_ink(|dark| {
        let pick = |l: u32, d: u32| hex(if dark { d } else { l });
        for a in Accent::ALL {
            theme::set_accent(a);
            assert_eq!(color::signature(), pick(0x7a2d5c, 0xe6a3cc), "{a:?}");
            assert_eq!(color::signature_foreground(), pick(0xffffff, 0x1a120d), "{a:?}");
            assert_eq!(color::signature_hover(), alpha(pick(0x7a2d5c, 0xe6a3cc), 0.8), "{a:?}");
            assert_ne!(color::signature(), hex(0xd97757), "{a:?}: not the clay");
        }
        assert!(contrast(if dark { 0x1a120d } else { 0xffffff }, if dark { 0xe6a3cc } else { 0x7a2d5c }) >= 4.5);
    });
}

/// B(iv), B(v) in the AI panel: the composer keeps its 12 corners and
/// its 1pt ring over its frame in the themes from before; Ink's has 14
/// corners and the glow.
#[test]
fn the_composer_is_as_before_and_inks_is_rounder_with_a_glow() {
    use super::{shadow, shape};
    use crate::agent_panel::composer_shadow;
    in_each_theme_from_before(|at| {
        let mut ringed = shadow::frame();
        ringed.push(shadow::ring(color::ring(), 1.));
        assert_eq!(composer_shadow(true), ringed, "{at}");
        assert_eq!(composer_shadow(false), shadow::frame(), "{at}");
        assert_eq!(shape::composer_r(), 12., "{at}");
    });
    in_ink(|dark| {
        let ringed = composer_shadow(true);
        let frame = shadow::frame();
        assert_eq!(ringed[..frame.len()], frame[..]);
        assert_eq!(ringed[frame.len()..], shadow::focus()[..]);
        assert_eq!(ringed.last().unwrap().color, alpha(color::ring(), if dark { 0.30 } else { 0.12 }));
        assert_eq!(composer_shadow(false), frame);
        assert_eq!(shape::composer_r(), 14.);
    });
}

/// B(vi) in the AI panel: Send turning into Stop fades in `pop`'s time,
/// 150 ms in the themes from before and Ink's 120.
#[test]
fn send_turning_into_stop_fades_as_before_and_inks_is_quicker() {
    use super::motion;
    in_each_theme_from_before(|at| assert_eq!(crate::agent_panel::swap_fade().as_millis(), 150, "{at}"));
    in_ink(|_| assert_eq!(crate::agent_panel::swap_fade(), motion::pop()));
    in_ink(|_| assert_eq!(crate::agent_panel::swap_fade().as_millis(), 120));
}
