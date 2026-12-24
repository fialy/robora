//! The shapes (corners, control heights, UI text): Default keeps today's,
//! Studio has Claude's app's.

use super::shape;
use crate::theme::{self, Theme};

/// The radii and the dialog title that Ink changes: the three themes
/// from before keep theirs.
#[test]
fn the_themes_from_before_keep_their_radii_and_ink_has_its_own() {
    let all = || [shape::menu_r(), shape::tip_r(), shape::card_r(), shape::dialog_r(), shape::toast_r(), shape::dialog_title()];
    for t in [Theme::Default, Theme::Studio, Theme::Paper] {
        theme::set_theme(t);
        assert_eq!(all(), [10., 10., 10., 10., 8., 17.], "{t:?}");
    }
    theme::set_theme(Theme::Ink);
    assert_eq!(all(), [12., 12., 12., 16., 12., 20.]);
    theme::set_theme(Theme::Default);
}

#[test]
fn default_keeps_todays_shapes_and_studio_has_its_own() {
    theme::set_theme(Theme::Default);
    assert_eq!((shape::radius(), shape::radius_small()), (6., 4.));
    assert_eq!((shape::ui_text(), shape::ui_small(), shape::ui_caption()), (13., 12., 11.));
    assert_eq!((shape::control_h(), shape::control_h_small()), (None, None), "sized by their padding, as today");

    theme::set_theme(Theme::Studio);
    assert_eq!((shape::radius(), shape::radius_small()), (8., 4.));
    assert_eq!((shape::ui_text(), shape::ui_small(), shape::ui_caption()), (14., 13., 12.));
    assert_eq!((shape::control_h(), shape::control_h_small()), (Some(32.), Some(28.)));

    // Ink has Studio's shapes.
    theme::set_theme(Theme::Ink);
    assert_eq!((shape::radius(), shape::radius_small()), (8., 4.));
    assert_eq!((shape::ui_text(), shape::ui_small(), shape::ui_caption()), (14., 13., 12.));
    assert_eq!((shape::control_h(), shape::control_h_small()), (Some(32.), Some(28.)));
    theme::set_theme(Theme::Default);
}
