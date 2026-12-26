//! The video window's look: what a button is drawn like, that it reads in
//! every theme, and what moves.

use super::{EDGE, RISE, TURN, Tone, Turn, look, loudness, over_and_back, ring, strip, wash};
use crate::design::color;
use crate::design::theme_tests::{contrast, hold_look};
use crate::theme::{self, Accent, Theme};
use gpui::{Hsla, Rgba};
use std::time::Instant;

const TONES: [Tone; 3] = [Tone::Plain, Tone::On, Tone::Red];

fn hex(c: Hsla) -> u32 {
    let c = Rgba::from(c);
    let b = |x: f32| (x * 255.).round() as u32;
    b(c.r) << 16 | b(c.g) << 8 | b(c.b)
}

#[test]
fn a_button_sinks_and_rises_and_its_foot_stays() {
    for tone in TONES {
        for (hover, press) in [(false, false), (true, false), (true, true), (false, true)] {
            for enabled in [true, false] {
                let l = look(tone, enabled, hover, press, false);
                assert_eq!(l.down + l.lip, EDGE, "{tone:?}");
                assert!(l.down >= -RISE && l.lip >= 0.);
                let still = look(tone, enabled, hover, press, true);
                assert_eq!((still.down, still.lip), (0., EDGE), "Reduce Motion");
            }
        }
    }
    let at = |tone, hover, press| look(tone, true, hover, press, false);
    assert_eq!((at(Tone::Plain, true, false).down, at(Tone::Plain, true, false).lip), (-1., 3.));
    assert_eq!((at(Tone::Plain, true, true).down, at(Tone::Plain, true, true).lip), (2., 0.));
    assert_eq!((at(Tone::On, false, false).down, at(Tone::On, false, false).lip), (1., 1.));
    // One that can't be pressed doesn't answer the mouse.
    assert_eq!(look(Tone::Plain, false, true, true, false), look(Tone::Plain, false, false, false, false));
}

#[test]
fn it_reads_in_every_theme() {
    let _look = hold_look();
    let was = (theme::dark(), theme::theme(), theme::accent());
    for t in [Theme::Default, Theme::Studio, Theme::Paper, Theme::Ink] {
        for dark in [false, true] {
            for a in Accent::ALL {
                theme::set_theme(t);
                theme::set_dark(dark);
                theme::set_accent(a);
                let at = format!("{t:?} dark {dark} {a:?}");
                for tone in TONES {
                    for (hover, press) in [(false, false), (true, false), (true, true)] {
                        let l = look(tone, true, hover, press, false);
                        let c = contrast(hex(l.text), hex(l.fill));
                        assert!(c >= 4.5, "{at} {tone:?} {hover} {press}: {c:.2}");
                        assert!([l.fill, l.border, l.edge].iter().all(|c| c.a == 1.), "its edge would show through");
                    }
                }
                for rec in [false, true] {
                    let c = contrast(hex(color::foreground()), hex(strip(rec).1));
                    assert!(c >= 4.5, "{at} strip {rec}: {c:.2}");
                    let c = contrast(hex(color::muted_foreground()), hex(strip(rec).1));
                    assert!(c >= 4., "{at} strip, muted {rec}: {c:.2}");
                }
                assert!(contrast(hex(color::foreground()), hex(wash())) >= 4.5, "{at} a number under the mouse");
            }
        }
    }
    theme::set_dark(was.0);
    theme::set_theme(was.1);
    theme::set_accent(was.2);
}

#[test]
fn a_change_takes_its_time_or_none() {
    let _look = hold_look();
    let start = Instant::now();
    let (a, b) = (look(Tone::Plain, true, false, false, false), look(Tone::On, true, false, false, false));
    let mut turn = None;
    assert_eq!(Turn::at(&mut turn, a, TURN, start, false), (a, false), "there from the first");
    assert_eq!(Turn::at(&mut turn, b, TURN, start, false).1, true);
    let half = Turn::at(&mut turn, b, TURN, start + TURN / 4, false).0;
    assert!(half.down > a.down && half.down < b.down);
    // Back before it got there: from where it is.
    let back = Turn::at(&mut turn, a, TURN, start + TURN / 4, false).0;
    assert!((back.down - half.down).abs() < 0.001);
    assert_eq!(Turn::at(&mut turn, a, TURN, start + TURN * 2, false), (a, false), "it ends");
    assert_eq!(Turn::at(&mut turn, b, TURN, start + TURN * 2, true), (b, false), "Reduce Motion: at once");
}

#[test]
fn a_new_number_lands_a_little_over() {
    assert!(over_and_back(0.).abs() < 0.001 && (over_and_back(1.) - 1.).abs() < 0.001);
    let most = (0..=100).map(|i| over_and_back(i as f32 / 100.)).fold(0., f32::max);
    assert!(most > 1.02 && most < 1.12, "{most}");
}

#[test]
fn the_ring_follows_the_voice() {
    assert_eq!((ring(Some(0.)), ring(Some(1.)), ring(Some(9.)), ring(None)), (3., 9., 9., 5.));
    assert_eq!((loudness(-160.), loudness(-10.), loudness(0.), loudness(f32::NAN), loudness(f32::NEG_INFINITY)), (0., 1., 1., 0., 0.));
    assert!(loudness(-30.) > 0.4 && loudness(-30.) < 0.6);
}
