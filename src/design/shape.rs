//! Shapes that follow the theme: corner radii, control heights and the
//! UI's text sizes (not the note's: that's the Editor settings' look).
//! Default keeps today's; Studio has Claude's desktop app's: softer
//! corners, 32pt controls, 14pt UI text.

use crate::theme::{Theme, theme};

/// Studio's shapes; Ink has them too.
fn studio() -> bool {
    matches!(theme(), Theme::Studio | Theme::Ink)
}

fn ink() -> bool {
    theme() == Theme::Ink
}

/// Controls, menus, popups' rows: 6, Studio 8.
pub fn radius() -> f32 {
    if studio() { 8. } else { 6. }
}

/// Small chips and marks: 4 in both.
pub fn radius_small() -> f32 {
    4.
}

/// UI text (rows, labels, buttons): 13, Studio 14.
pub fn ui_text() -> f32 {
    if studio() { 14. } else { 13. }
}

/// Smaller UI text (notes under a setting, buttons' labels): 12, Studio 13.
pub fn ui_small() -> f32 {
    if studio() { 13. } else { 12. }
}

/// Captions: 11, Studio 12.
pub fn ui_caption() -> f32 {
    if studio() { 12. } else { 11. }
}

/// A control's height: Studio 32; `None` keeps today's (its padding).
pub fn control_h() -> Option<f32> {
    studio().then_some(32.)
}

/// A small control's height: Studio 28; `None` keeps today's.
pub fn control_h_small() -> Option<f32> {
    studio().then_some(28.)
}

/// A dialog's or full-window message's title: 17 (the settings' section
/// titles' size); Ink 20.
pub fn dialog_title() -> f32 {
    if ink() { 20. } else { 17. }
}

/// A dialog card's corners: 10, Ink 16.
pub fn dialog_r() -> f32 {
    if ink() { 16. } else { 10. }
}

/// A card's or floating bar's corners (a pack's card, the link preview,
/// the format bar): 10, Ink 12.
pub fn card_r() -> f32 {
    if ink() { 12. } else { 10. }
}

/// The AI panel's composer's corners: 12, Ink 14.
pub fn composer_r() -> f32 {
    if ink() { 14. } else { 12. }
}

/// A toast's corners: 8, Ink 12.
pub fn toast_r() -> f32 {
    if ink() { 12. } else { 8. }
}

/// Menus (row 24: one size system, what he's seen since 884 kept): the
/// card's radius and padding, a row's height, radius and side padding,
/// the gap between a row's tick, icon and label, a separator's inset.
/// Ink's card radius is 12.
pub fn menu_r() -> f32 {
    if ink() { 12. } else { 10. }
}
pub fn menu_pad() -> f32 {
    4.
}
pub fn menu_row_h() -> f32 {
    32.
}
pub fn menu_row_r() -> f32 {
    8.
}
pub fn menu_row_px() -> f32 {
    8.
}
pub fn menu_gap() -> f32 {
    8.
}
pub fn rule_inset() -> f32 {
    12.
}
/// Menu text: 14 on a 20 line (row 24 keeps it a point above UI text,
/// for reading at a glance).
pub fn menu_text() -> f32 {
    14.
}
pub fn menu_line() -> f32 {
    20.
}

/// A tooltip's radius (Ink 12) and padding.
pub fn tip_r() -> f32 {
    if ink() { 12. } else { 10. }
}
pub fn tip_px() -> f32 {
    12.
}
pub fn tip_py() -> f32 {
    6.
}

#[cfg(test)]
mod tests {
    /// The fold changes no size: each is what `design::G` gave.
    #[test]
    fn the_fold_keeps_every_size() {
        use super::*;
        assert_eq!([menu_r(), menu_pad(), menu_row_h(), menu_row_r(), menu_row_px(), menu_gap(), rule_inset()], [10., 4., 32., 8., 8., 8., 12.]);
        assert_eq!([menu_text(), menu_line()], [14., 20.]);
        assert_eq!([tip_r(), tip_px(), tip_py()], [10., 12., 6.]);
        assert_eq!(dialog_title(), 17.);
    }
}
