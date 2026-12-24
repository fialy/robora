//! Icons: SVGs from `assets/icons/` (Lucide, ISC; see THIRD_PARTY.md),
//! compiled into the binary and served to GPUI through [`Assets`].
//!
//! Draw one with [`icon`]: `icon("file-text", 18., color::sidebar_text())`.
//! GPUI paints an SVG as a mask in the element's text colour, so Lucide's
//! `stroke="currentColor"` takes whatever colour is passed here.

use gpui::{AssetSource, Hsla, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;

/// Every icon, by the path GPUI asks for (`icons/<name>.svg`).
const ICONS: &[(&str, &[u8])] = &[
    ("icons/chevron-down.svg", include_bytes!("../../assets/icons/chevron-down.svg")),
    ("icons/chevron-right.svg", include_bytes!("../../assets/icons/chevron-right.svg")),
    ("icons/copy.svg", include_bytes!("../../assets/icons/copy.svg")),
    ("icons/lock.svg", include_bytes!("../../assets/icons/lock.svg")),
    ("icons/lock-open.svg", include_bytes!("../../assets/icons/lock-open.svg")),
    ("icons/pencil-off.svg", include_bytes!("../../assets/icons/pencil-off.svg")),
    ("icons/download.svg", include_bytes!("../../assets/icons/download.svg")),
    ("icons/ellipsis.svg", include_bytes!("../../assets/icons/ellipsis.svg")),
    ("icons/grip-vertical.svg", include_bytes!("../../assets/icons/grip-vertical.svg")),
    ("icons/file.svg", include_bytes!("../../assets/icons/file.svg")),
    ("icons/file-plus.svg", include_bytes!("../../assets/icons/file-plus.svg")),
    ("icons/file-text.svg", include_bytes!("../../assets/icons/file-text.svg")),
    ("icons/folder.svg", include_bytes!("../../assets/icons/folder.svg")),
    ("icons/folder-input.svg", include_bytes!("../../assets/icons/folder-input.svg")),
    ("icons/graduation-cap.svg", include_bytes!("../../assets/icons/graduation-cap.svg")),
    ("icons/message-circle.svg", include_bytes!("../../assets/icons/message-circle.svg")),
    ("icons/message-circle-plus.svg", include_bytes!("../../assets/icons/message-circle-plus.svg")),
    ("icons/chevron-left.svg", include_bytes!("../../assets/icons/chevron-left.svg")),
    ("icons/headphones.svg", include_bytes!("../../assets/icons/headphones.svg")),
    ("icons/panel-left.svg", include_bytes!("../../assets/icons/panel-left.svg")),
    ("icons/panel-right.svg", include_bytes!("../../assets/icons/panel-right.svg")),
    ("icons/sparkles.svg", include_bytes!("../../assets/icons/sparkles.svg")),
    ("icons/play.svg", include_bytes!("../../assets/icons/play.svg")),
    ("icons/clip-bar.svg", include_bytes!("../../assets/icons/clip-bar.svg")),
    ("icons/clip-knob.svg", include_bytes!("../../assets/icons/clip-knob.svg")),
    ("icons/pause.svg", include_bytes!("../../assets/icons/pause.svg")),
    ("icons/square.svg", include_bytes!("../../assets/icons/square.svg")),
    ("icons/circle.svg", include_bytes!("../../assets/icons/circle.svg")),
    ("icons/log-face.svg", include_bytes!("../../assets/icons/log-face.svg")),
    ("icons/log-open-rim.svg", include_bytes!("../../assets/icons/log-open-rim.svg")),
    ("icons/log-open-outer.svg", include_bytes!("../../assets/icons/log-open-outer.svg")),
    ("icons/log-open-inner.svg", include_bytes!("../../assets/icons/log-open-inner.svg")),
    ("icons/log-open-heart.svg", include_bytes!("../../assets/icons/log-open-heart.svg")),
    ("icons/pencil.svg", include_bytes!("../../assets/icons/pencil.svg")),
    ("icons/pin.svg", include_bytes!("../../assets/icons/pin.svg")),
    ("icons/pin-off.svg", include_bytes!("../../assets/icons/pin-off.svg")),
    ("icons/plus.svg", include_bytes!("../../assets/icons/plus.svg")),
    ("icons/square-pen.svg", include_bytes!("../../assets/icons/square-pen.svg")),
    ("icons/rotate-ccw-clock.svg", include_bytes!("../../assets/icons/rotate-ccw-clock.svg")),
    ("icons/x.svg", include_bytes!("../../assets/icons/x.svg")),
    ("icons/search.svg", include_bytes!("../../assets/icons/search.svg")),
    ("icons/trash.svg", include_bytes!("../../assets/icons/trash.svg")),
    ("icons/mic.svg", include_bytes!("../../assets/icons/mic.svg")),
    ("icons/smartphone.svg", include_bytes!("../../assets/icons/smartphone.svg")),
    ("icons/image.svg", include_bytes!("../../assets/icons/image.svg")),
    ("icons/image-off.svg", include_bytes!("../../assets/icons/image-off.svg")),
    ("icons/arrow-up.svg", include_bytes!("../../assets/icons/arrow-up.svg")),
    ("icons/arrow-down.svg", include_bytes!("../../assets/icons/arrow-down.svg")),
    ("icons/check.svg", include_bytes!("../../assets/icons/check.svg")),
    ("icons/alert-circle.svg", include_bytes!("../../assets/icons/alert-circle.svg")),
    ("icons/settings.svg", include_bytes!("../../assets/icons/settings.svg")),
    ("icons/app-window.svg", include_bytes!("../../assets/icons/app-window.svg")),
    ("icons/columns-2.svg", include_bytes!("../../assets/icons/columns-2.svg")),
    ("icons/bold.svg", include_bytes!("../../assets/icons/bold.svg")),
    ("icons/italic.svg", include_bytes!("../../assets/icons/italic.svg")),
    ("icons/underline.svg", include_bytes!("../../assets/icons/underline.svg")),
    ("icons/strikethrough.svg", include_bytes!("../../assets/icons/strikethrough.svg")),
    ("icons/code.svg", include_bytes!("../../assets/icons/code.svg")),
    ("icons/link.svg", include_bytes!("../../assets/icons/link.svg")),
    ("icons/type.svg", include_bytes!("../../assets/icons/type.svg")),
    ("icons/heading-1.svg", include_bytes!("../../assets/icons/heading-1.svg")),
    ("icons/heading-2.svg", include_bytes!("../../assets/icons/heading-2.svg")),
    ("icons/heading-3.svg", include_bytes!("../../assets/icons/heading-3.svg")),
    ("icons/list.svg", include_bytes!("../../assets/icons/list.svg")),
    ("icons/list-ordered.svg", include_bytes!("../../assets/icons/list-ordered.svg")),
    ("icons/list-todo.svg", include_bytes!("../../assets/icons/list-todo.svg")),
    ("icons/user.svg", include_bytes!("../../assets/icons/user.svg")),
    ("icons/log-in.svg", include_bytes!("../../assets/icons/log-in.svg")),
    ("icons/log-out.svg", include_bytes!("../../assets/icons/log-out.svg")),
    ("icons/package.svg", include_bytes!("../../assets/icons/package.svg")),
    ("icons/upload.svg", include_bytes!("../../assets/icons/upload.svg")),
    ("icons/circle-question-mark.svg", include_bytes!("../../assets/icons/circle-question-mark.svg")),
];

/// The app's asset source: register with `Application::with_assets(Assets)`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(p, _)| *p == path).map(|(_, b)| Cow::Borrowed(*b)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

/// An icon `size` points square, in `color`. `name` is the file name in
/// `assets/icons/` without `.svg`. An unknown name draws nothing (and
/// GPUI logs the failed load).
pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads_and_is_svg() {
        for (path, _) in ICONS {
            let bytes = Assets.load(path).unwrap().expect(path);
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.contains("<svg") && text.contains("currentColor"), "{path}");
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
        assert_eq!(Assets.list("icons/").unwrap().len(), ICONS.len());
    }
}
