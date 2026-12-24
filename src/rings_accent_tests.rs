//! "Rings in the accent colour" (rings-accent.md): off, the icon's own
//! colours; on, the accent's, the outer ring 3:1 against the AI panel.

use super::{MIN_CONTRAST, Tone, contrast, icon_tone, set_rings_accent, tone};
use crate::theme::{self, Accent, Theme};
use gpui::{Hsla, TestAppContext};

const TONES: [Tone; 4] = [Tone::Outer, Tone::Light, Tone::Pink, Tone::Heart];

/// Each test on its own thread has its own switch; this keeps them in
/// turn all the same.
static HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn hex(c: Hsla) -> u32 {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u32;
    (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
}

/// The largest difference of one channel, out of 255.
fn apart(a: u32, b: u32) -> u32 {
    (0..3).map(|i| ((a >> (8 * i)) & 0xff).abs_diff((b >> (8 * i)) & 0xff)).max().unwrap()
}

fn each_look(mut f: impl FnMut(Theme, bool)) {
    let _look = crate::design::theme_tests::hold_look();
    let (was_theme, was_dark) = (theme::theme(), theme::dark());
    for t in [Theme::Default, Theme::Studio, Theme::Paper, Theme::Ink] {
        for dark in [false, true] {
            theme::set_theme(t);
            theme::set_dark(dark);
            f(t, dark);
        }
    }
    theme::set_theme(was_theme);
    theme::set_dark(was_dark);
}

#[test]
fn off_the_rings_are_the_icons_for_every_accent() {
    let _g = HELD.lock().unwrap_or_else(|e| e.into_inner());
    set_rings_accent(false);
    let was = theme::accent();
    each_look(|t, dark| {
        for a in Accent::ALL {
            theme::set_accent(a);
            for tn in TONES {
                if tn == Tone::Outer && dark {
                    continue;
                }
                assert_eq!(hex(tone(tn)), icon_tone(tn, dark), "{a:?} {t:?} dark {dark} {tn:?}");
            }
        }
    });
    theme::set_accent(was);
}

/// With Purpleheart they're the icon's, within a hair; on dark only the
/// outer ring may be brighter, where the icon's would fall under 3:1.
#[test]
fn on_with_purpleheart_they_are_the_icons_within_a_hair() {
    let _g = HELD.lock().unwrap_or_else(|e| e.into_inner());
    set_rings_accent(true);
    let was = theme::accent();
    theme::set_accent(Accent::Purpleheart);
    each_look(|t, dark| {
        for tn in TONES {
            let (got, icon) = (hex(tone(tn)), icon_tone(tn, dark));
            if tn == Tone::Outer && dark {
                continue;
            }
            assert!(apart(got, icon) <= 4, "{t:?} dark {dark} {tn:?}: {got:06x} against {icon:06x}");
        }
    });
    theme::set_accent(was);
    set_rings_accent(false);
}

/// Off, on a dark page: the icon's outer ring lightened just enough to
/// stand 3:1 against the AI panel; one step less would not.
#[test]
fn off_the_dark_outer_ring_is_lightened_just_enough() {
    let _g = HELD.lock().unwrap_or_else(|e| e.into_inner());
    set_rings_accent(false);
    let icon: Hsla = gpui::rgb(icon_tone(Tone::Outer, true)).into();
    let white: Hsla = gpui::rgb(0xffffff).into();
    each_look(|t, dark| {
        if !dark {
            return;
        }
        let surface = crate::design::color::agent_surface();
        let got = tone(Tone::Outer);
        assert!(contrast(got, surface) >= MIN_CONTRAST, "{t:?}: {:.2}", contrast(got, surface));
        let step = (0..=20)
            .find(|&k| apart(hex(crate::design::mix(icon, white, k as f32 * 0.05)), hex(got)) <= 1)
            .unwrap_or_else(|| panic!("{t:?}: {:06x} isn't the icon's lightened", hex(got)));
        assert!(step > 0, "{t:?}: the icon's is under 3:1 today");
        let less = crate::design::mix(icon, white, (step - 1) as f32 * 0.05);
        assert!(contrast(less, surface) < MIN_CONTRAST, "{t:?}: step {step} is more than enough");
    });
}

#[test]
fn on_the_outer_ring_stands_out_three_to_one_for_every_accent() {
    let _g = HELD.lock().unwrap_or_else(|e| e.into_inner());
    set_rings_accent(true);
    let was = theme::accent();
    each_look(|t, dark| {
        for a in Accent::ALL {
            theme::set_accent(a);
            let c = contrast(tone(Tone::Outer), crate::design::color::agent_surface());
            assert!(c >= MIN_CONTRAST, "{a:?} {t:?} dark {dark}: {c:.2}");
            // And it is the accent's: not the icon's colour, but Purpleheart's.
            if a != Accent::Purpleheart {
                assert_ne!(hex(tone(Tone::Heart)), icon_tone(Tone::Heart, dark), "{a:?}");
            }
        }
    });
    theme::set_accent(was);
    set_rings_accent(false);
}

/// The switch in a window: at once; saved, and read at the next start.
#[gpui::test]
fn the_switch_works_at_once_and_after_a_restart(cx: &mut TestAppContext) {
    use crate::settings::Change;
    use crate::settings_overlay::SettingsHost;
    let _g = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("rings-accent");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    theme::set_accent(Accent::Blue);
    let dark = theme::dark();
    for on in [true, false, true] {
        ws.update_in(cx, |ws, window, cx| { ws.store_setting(&Change::RingsAccent(on), window, cx); });
        assert_eq!(hex(tone(Tone::Heart)) == icon_tone(Tone::Heart, dark), !on, "on: {on}");
    }
    set_rings_accent(false);
    cx.update(|_, cx| crate::app::init(cx));
    assert_ne!(hex(tone(Tone::Heart)), icon_tone(Tone::Heart, dark), "on after a restart");
    set_rings_accent(false);
}
