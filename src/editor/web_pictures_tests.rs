//! "Load pictures from the web" (Settings › Privacy): off, a note's web
//! picture isn't downloaded; it says why instead.

use super::{Editor, image};
use gpui::{AppContext, IntoElement, TestAppContext, point, px, size};
use learning_skills_core::{Block, BlockId, BlockKind, Document};

const URL: &str = "https://example.invalid/web-pictures-test.png";

#[gpui::test]
fn with_web_pictures_off_a_web_picture_is_not_downloaded(cx: &mut TestAppContext) {
    let _dir = crate::persistence::TestDir::new("web-pictures-off");
    image::set_web_pictures(false);
    let pic = Block::new(BlockId(1), BlockKind::Image { src: URL.into(), alt: None, width: None });
    let doc = Document { blocks: vec![pic], ..Document::default() };
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, doc)));
    let e = editor.clone();
    cx.draw(point(px(0.), px(0.)), size(px(900.), px(700.)), move |_, _| e.clone().into_any_element());
    assert!(!image::fetching(URL), "no download was started");
    assert!(cx.debug_bounds("web-pictures-off").is_some(), "the picture says why it isn't shown");
    image::set_web_pictures(true);
}
