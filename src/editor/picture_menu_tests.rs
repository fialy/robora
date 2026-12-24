//! A picture's right-click (right-click-menus.md, "The editor: a picture").

use crate::editor::Editor;
use crate::editor::image;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use learning_skills_core::editor::{Pos, Sel};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const PIC: BlockId = BlockId(2);

/// A 300×200 PNG.
fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::new(300, 200).write_to(&mut out, ::image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A paragraph, the picture `src` (stored in the test's assets unless it's
/// a URL), and a paragraph.
fn note(src: &str, width: Option<f32>) -> Document {
    let mut a = Block::new(BlockId(1), BlockKind::Text);
    a.text = RichText::plain("Before the picture.");
    let pic = Block::new(PIC, BlockKind::Image { src: src.into(), alt: None, width });
    let mut b = Block::new(BlockId(3), BlockKind::Text);
    b.text = RichText::plain("After the picture.");
    Document { blocks: vec![a, pic, b], ..Document::default() }
}

fn open(cx: &mut TestAppContext, doc: Document) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

/// The picture "cat.png" in a test library, in a note.
/// Also returns where the stored file is (its name gets a unique prefix).
fn with_cat<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    width: Option<f32>,
) -> (crate::persistence::TestDir, std::path::PathBuf, Entity<Editor>, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    let src = image::store_image(&png(), "png", Some("cat")).unwrap();
    let file = crate::persistence::assets_dir().join(&src);
    let (ed, cx) = open(cx, note(&src, width));
    (dir, file, ed, cx)
}

/// The picture as it's drawn.
fn frame(cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds("picture-frame-2").expect("the picture was drawn")
}

fn right_click_picture(ed: &Entity<Editor>, cx: &mut VisualTestContext) {
    // Where it's drawn, not where the editor recorded it. (A picture that
    // isn't there has only its placeholder's box.)
    let drawn = cx.debug_bounds("picture-frame-2");
    let p = drawn.or_else(|| ed.read_with(cx, |ed, _| ed.images.boxes.borrow().get(&PIC).copied())).expect("the picture was drawn").center();
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn row(cx: &mut VisualTestContext, id: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(Box::leak(id.to_string().into_boxed_str()))
}

fn click_row(cx: &mut VisualTestContext, id: &str) {
    let p = row(cx, id).unwrap_or_else(|| panic!("{id} is shown")).center();
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_click(p, Modifiers::none());
    cx.run_until_parked();
}

fn width(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<f32> {
    ed.read_with(cx, |ed, _| match &ed.core.doc.blocks[1].kind {
        BlockKind::Image { width, .. } => *width,
        k => panic!("not a picture: {k:?}"),
    })
}

/// Its own rows, in order; none of the text's.
#[gpui::test]
fn a_pictures_menu_has_its_own_rows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, _file, ed, cx) = with_cat(cx, "pic-menu-rows", None);
    right_click_picture(&ed, cx);
    let mut last = gpui::px(-1.);
    for id in ["ctx-pic-open", "ctx-pic-copy", "ctx-pic-save", "ctx-pic-finder", "ctx-pic-replace", "ctx-pic-size", "ctx-pic-delete"] {
        let b = row(cx, id).unwrap_or_else(|| panic!("{id} is shown"));
        assert!(b.top() > last, "{id} in order");
        last = b.top();
    }
    assert!(row(cx, "ctx-cut").is_none(), "not the text's menu");
    assert!(row(cx, "ctx-pic-address").is_none(), "a picture of the library has no web address");
    ed.read_with(cx, |ed, _| assert_eq!(ed.core.sel.map(|s| s.caret.block), Some(PIC), "the picture is selected"));
}

/// Open and Show in Finder act on the picture's own file.
#[gpui::test]
fn open_and_show_in_finder_use_its_file(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, file, ed, cx) = with_cat(cx, "pic-menu-open", None);
    image::LAUNCHED.with(|l| l.borrow_mut().clear());
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-open");
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-finder");
    assert_eq!(image::LAUNCHED.with(|l| l.borrow().clone()), [("open", file.clone()), ("reveal", file)]);
}

/// Copy Image puts the file's own bytes on the clipboard, as a PNG.
#[gpui::test]
fn copy_image_puts_the_picture_on_the_clipboard(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, file, ed, cx) = with_cat(cx, "pic-menu-copy", None);
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-copy");
    let item = cx.read_from_clipboard().expect("something was copied");
    let Some(gpui::ClipboardEntry::Image(img)) = item.entries().first() else { panic!("not a picture: {item:?}") };
    assert_eq!(img.format, gpui::ImageFormat::Png);
    assert_eq!(img.bytes, std::fs::read(&file).unwrap());
}

/// Size ▸: the current size ticked; a pick sets the width as one undo step.
#[gpui::test]
fn size_sets_the_width_as_one_step(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, _file, ed, cx) = with_cat(cx, "pic-menu-size", None);
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-size");
    assert!(row(cx, "ctx-pic-size-original-checked").is_some(), "no width: Original Size is ticked");
    click_row(cx, "ctx-pic-size-medium");
    assert_eq!(width(&ed, cx), Some(400.));
    assert!(row(cx, "ctx-pic-delete").is_none(), "the menu closed");
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-size");
    assert!(row(cx, "ctx-pic-size-medium-checked").is_some() && row(cx, "ctx-pic-size-original-checked").is_none());
    click_row(cx, "ctx-pic-size-original");
    assert_eq!(width(&ed, cx), None, "Original Size clears the width");
    ed.update(cx, |ed, _| assert!(ed.core.undo()));
    assert_eq!(width(&ed, cx), Some(400.), "one undo step back");
}

/// Full Width: the column's width now.
#[gpui::test]
fn full_width_is_the_columns_width(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, _file, ed, cx) = with_cat(cx, "pic-menu-full", Some(240.));
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-size");
    assert!(row(cx, "ctx-pic-size-small-checked").is_some());
    click_row(cx, "ctx-pic-size-full");
    let column = ed.read_with(cx, |ed, _| ed.images.column.get());
    assert!(column > 300., "the column was measured: {column}");
    assert_eq!(width(&ed, cx), Some(column));
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-size");
    assert!(row(cx, "ctx-pic-size-full-checked").is_some(), "Full Width is ticked");
}

/// Delete takes the block out (⌘Z brings it back); the file stays.
#[gpui::test]
fn delete_removes_the_block_and_keeps_the_file(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, file, ed, cx) = with_cat(cx, "pic-menu-delete", None);
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-delete");
    ed.read_with(cx, |ed, _| {
        assert_eq!(ed.core.doc.blocks.len(), 2);
        assert!(!ed.core.doc.blocks.iter().any(|b| matches!(b.kind, BlockKind::Image { .. })));
    });
    assert!(file.exists(), "the file stays in assets");
    ed.update(cx, |ed, _| assert!(ed.core.undo()));
    ed.read_with(cx, |ed, _| assert_eq!(ed.core.doc.blocks[1].id, PIC, "back"));
}

/// A web picture has Copy Image Address; with no file yet, Open is off.
#[gpui::test]
fn a_web_picture_copies_its_address(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pic-menu-web");
    image::set_web_pictures(false);
    let url = "https://example.org/pictures/cat.png";
    let (ed, cx) = open(cx, note(url, None));
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-address");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(url));
    image::LAUNCHED.with(|l| l.borrow_mut().clear());
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-open");
    assert!(image::LAUNCHED.with(|l| l.borrow().is_empty()), "no file: nothing opens");
    image::set_web_pictures(true);
}

/// The menu's file is only ever a plain name inside assets.
#[test]
fn only_a_plain_name_in_assets_is_a_file() {
    let _dir = crate::persistence::TestDir::new("pic-menu-file-of");
    let src = image::store_image(&png(), "png", Some("cat")).unwrap();
    assert_eq!(image::file_of(&src), Some(crate::persistence::assets_dir().join(&src)));
    std::fs::write(crate::persistence::assets_dir().join("notes.txt"), b"x").unwrap();
    for bad in ["../cat.png", "/etc/cat.png", "sub/cat.png", "notes.txt", "missing.png", "", "..", "./cat.png"] {
        assert_eq!(image::file_of(bad), None, "{bad:?}");
    }
}

/// Save As… suggests the name the picture came with: the stored prefix
/// gone, else its alt text, else the note's title.
#[test]
fn save_as_suggests_the_pictures_own_name() {
    use crate::editor::picture_menu::save_as_name;
    assert_eq!(save_as_name("8cec6a05-cat.png", "png", None, "Pets", 1, false), "cat.png");
    let pasted = "0b5a3f3e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.png";
    assert_eq!(save_as_name(pasted, "png", Some("A cat: asleep"), "Pets", 1, false), "A cat- asleep.png");
    assert_eq!(save_as_name(pasted, "png", None, "Pets", 1, false), "Pets picture.png");
    assert_eq!(save_as_name(pasted, "png", None, "Pets", 2, true), "Pets picture 2.png");
    assert_eq!(save_as_name(pasted, "png", None, "", 1, false), "Untitled picture.png");
    assert_eq!(save_as_name(pasted, "png", Some(&"x".repeat(100)), "Pets", 1, false).chars().count(), 60 + 4, "alt cut to 60");
    assert_eq!(save_as_name("https://example.com/img/owl.jpg?w=200", "jpg", None, "Birds", 1, false), "owl.jpg");
    assert_eq!(save_as_name("https://example.com/render?id=3", "png", None, "Birds", 1, false), "Birds picture.png");
}

/// Save As… copies the file, byte for byte, where the panel says.
#[gpui::test]
fn save_as_copies_the_file(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (dir, file, ed, cx) = with_cat(cx, "pic-menu-save", None);
    let to = std::env::temp_dir().join(format!("lsk-pic-save-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&to);
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-save");
    assert!(cx.did_prompt_for_new_path(), "the save panel opens");
    let pick = to.clone();
    cx.simulate_new_path_selection(move |_| Some(pick));
    cx.run_until_parked();
    assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(&file).unwrap(), "the same bytes");
    let _ = std::fs::remove_file(&to);
    drop(dir);
}

/// Replace… puts another file in its place: the alt text kept, a set width
/// kept but no wider than the new picture, one undo step; the old file
/// stays in assets.
#[gpui::test]
fn replace_keeps_the_alt_text_and_caps_the_width(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("pic-menu-replace");
    let old = image::store_image(&png(), "png", Some("cat")).unwrap();
    let mut doc = note(&old, Some(560.));
    doc.blocks[1].kind = BlockKind::Image { src: old.clone(), alt: Some("A cat".into()), width: Some(560.) };
    let (ed, cx) = open(cx, doc);
    // The new picture: a 300-pixel-wide PNG outside the library.
    let new = std::env::temp_dir().join(format!("lsk-pic-new-{}.png", std::process::id()));
    std::fs::write(&new, png()).unwrap();
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-replace");
    assert!(cx.did_prompt_for_paths(), "the open panel opens");
    let pick = new.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![pick]));
    cx.run_until_parked();
    let kind = ed.read_with(cx, |ed, _| ed.core.doc.blocks[1].kind.clone());
    let BlockKind::Image { src, alt, width } = kind else { panic!("still a picture") };
    assert_ne!(src, old, "another file");
    assert!(src.contains("lsk-pic-new"), "stored under its own name: {src}");
    assert_eq!(alt.as_deref(), Some("A cat"), "the alt text stays");
    assert_eq!(width, Some(300.), "no wider than the new picture");
    assert!(crate::persistence::assets_dir().join(&old).exists(), "the old file stays");
    ed.update(cx, |ed, _| ed.core.undo());
    let back = ed.read_with(cx, |ed, _| ed.core.doc.blocks[1].kind.clone());
    assert_eq!(back, BlockKind::Image { src: old, alt: Some("A cat".into()), width: Some(560.) }, "one undo step");
    let _ = std::fs::remove_file(&new);
}

fn alt(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<String> {
    ed.read_with(cx, |ed, _| match &ed.core.doc.blocks[1].kind {
        BlockKind::Image { alt, .. } => alt.clone(),
        k => panic!("not a picture: {k:?}"),
    })
}

fn set_alt_field(ed: &Entity<Editor>, cx: &mut VisualTestContext, text: &str) {
    ed.update(cx, |ed, cx| {
        let field = ed.alt_edit.as_ref().expect("the card is open").field.clone();
        field.update(cx, |f, cx| f.set_text(text, cx));
        cx.notify();
    });
    cx.run_until_parked();
}

/// Edit Alt Text…: the card shows the alt text; Save sets it as one undo
/// step; Escape leaves it; an empty Save removes it.
#[gpui::test]
fn edit_alt_text_saves_cancels_and_removes(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, _file, ed, cx) = with_cat(cx, "pic-menu-alt", None);
    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-alt");
    assert!(row(cx, "alt-text-card").is_some(), "the card opens");
    assert!(row(cx, "alt-text-hint").is_some(), "an empty field says what it means");
    set_alt_field(&ed, cx, "A cat asleep");
    click_row(cx, "alt-text-save");
    assert!(row(cx, "alt-text-card").is_none(), "closed");
    assert_eq!(alt(&ed, cx).as_deref(), Some("A cat asleep"));

    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-alt");
    let shown = ed.read_with(cx, |ed, cx| ed.alt_edit.as_ref().unwrap().field.read(cx).text().to_string());
    assert_eq!(shown, "A cat asleep", "the card starts with it");
    set_alt_field(&ed, cx, "Something else");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(row(cx, "alt-text-card").is_none(), "Escape closes it");
    assert_eq!(alt(&ed, cx).as_deref(), Some("A cat asleep"), "and changes nothing");

    right_click_picture(&ed, cx);
    click_row(cx, "ctx-pic-alt");
    set_alt_field(&ed, cx, "");
    click_row(cx, "alt-text-save");
    assert_eq!(alt(&ed, cx), None, "empty removes it");
    ed.update(cx, |ed, _| ed.core.undo());
    assert_eq!(alt(&ed, cx).as_deref(), Some("A cat asleep"), "one undo step");
}

#[test]
fn alt_text_is_one_line_of_at_most_250() {
    use crate::editor::alt_text::{ALT_MAX, alt_hint, fit_alt};
    assert_eq!(fit_alt("two\nlines"), "two lines");
    assert_eq!(fit_alt(&"x".repeat(300)).chars().count(), ALT_MAX);
    assert_eq!(alt_hint("A cat", "8cec6a05-cat.png"), None);
    assert_eq!(alt_hint(&"x".repeat(212), "8cec6a05-cat.png").as_deref(), Some("212 / 250"));
    // Empty: what VoiceOver will say instead, from the same label.
    assert_eq!(alt_hint("", "8cec6a05-cat.png").as_deref(), Some("No alt text: VoiceOver will say \u{201c}Picture, cat.png\u{201d}."));
    assert_eq!(
        alt_hint(" ", "0b5a3f3e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.png").as_deref(),
        Some("No alt text: VoiceOver will say only \u{201c}Picture\u{201d}."),
        "a pasted picture has no name"
    );
}

/// VoiceOver says a picture's alt text, or with none its file's name.
#[test]
fn voiceover_says_the_alt_text_or_the_files_name() {
    use crate::editor::picture_menu::picture_label;
    assert_eq!(picture_label("8cec6a05-cat.png", Some("A cat asleep")), "A cat asleep");
    assert_eq!(picture_label("8cec6a05-cat.png", None), "Picture, cat.png", "the file's name, as the hint says");
    assert_eq!(picture_label("8cec6a05-cat.png", Some("  ")), "Picture, cat.png");
    assert_eq!(picture_label("0b5a3f3e-1c2d-4e5f-8a9b-0c1d2e3f4a5b.png", None), "Picture", "a pasted one has no name");
    assert_eq!(picture_label("https://example.com/owl.jpg", None), "Picture, owl.jpg");
    assert!(include_str!("render.rs").contains(".aria_label(super::picture_menu::picture_label(src, alt))"), "the picture carries it");
}

/// ⇧F10 (the keyboard's menu key on a Mac): the menu right-click would
/// open, for where the caret is. On a picture, the picture's own menu;
/// in text, the note's menu.
#[gpui::test]
fn shift_f10_opens_the_menu_where_the_caret_is(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, _file, ed, cx) = with_cat(cx, "pic-menu-keys", None);
    ed.update(cx, |ed, _| ed.core.set_sel(Sel::caret(Pos { block: PIC, offset: 0 })));
    cx.update(|window, cx| ed.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(row(cx, "ctx-pic-alt").is_some(), "on a picture: its menu");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(row(cx, "ctx-pic-alt").is_none(), "Escape closes it");

    ed.update(cx, |ed, _| ed.core.set_sel(Sel::caret(Pos { block: BlockId(3), offset: 2 })));
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(row(cx, "ctx-pic-alt").is_none(), "in text: not the picture's menu");
    assert!(ed.read_with(cx, |ed, _| ed.spell.menu.as_ref().is_some_and(|m| m.solid.is_none())), "the note's menu");
}

/// A 300×200 SVG, on its padded card.
const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect width="300" height="200"/></svg>"#;

/// Runs `check` for an SVG and a PNG, each as it is and resized to 200.
fn each_picture(cx: &mut TestAppContext, name: &str, check: impl Fn(&str, &Entity<Editor>, &mut VisualTestContext)) {
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new(name);
    let svg = image::store_image(SVG, "svg", Some("drawing")).unwrap();
    let png = image::store_image(&png(), "png", Some("cat")).unwrap();
    let (ed, cx) = open(cx, note(&svg, None));
    for (kind, src) in [("svg", &svg), ("png", &png)] {
        ed.update(cx, |ed, cx| {
            ed.core.doc = note(src, None);
            cx.notify();
        });
        cx.run_until_parked();
        let whole = frame(cx).size.width;
        check(kind, &ed, cx);
        ed.update(cx, |ed, cx| {
            ed.core.set_image_width(PIC, Some(200.));
            cx.notify();
        });
        cx.run_until_parked();
        assert!(frame(cx).size.width < whole, "{kind}: resized");
        check(&format!("{kind}, resized"), &ed, cx);
    }
}

/// The owner, 2026-12-21: a click on the text below an SVG landed on the
/// picture, whose click area was recorded below it.
#[gpui::test]
fn a_click_below_a_picture_is_in_the_text_there(cx: &mut TestAppContext) {
    each_picture(cx, "pic-below", |what, ed, cx| {
        let drawn = frame(cx);
        let line = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(3)).expect("laid out").bounds);
        assert!(line.top() >= drawn.bottom(), "{what}: the text is below the picture");
        for y in [line.top() + gpui::px(1.), line.center().y] {
            let at = gpui::point(drawn.center().x, y);
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
            ed.read_with(cx, |ed, _| assert_eq!(ed.core.sel.map(|s| s.caret.block), Some(BlockId(3)), "{what}: a click {y:?} down"));
        }
        // On the picture is still the picture.
        cx.simulate_click(drawn.center(), Modifiers::none());
        cx.run_until_parked();
        ed.read_with(cx, |ed, _| assert_eq!(ed.core.sel.map(|s| s.caret.block), Some(PIC), "{what}: a click on it"));
    });
}

/// What clicks, the menu, the drop line and Vim go by is what's drawn.
#[gpui::test]
fn a_pictures_recorded_box_is_where_its_drawn(cx: &mut TestAppContext) {
    each_picture(cx, "pic-box", |what, ed, cx| {
        let drawn = frame(cx);
        let kept = ed.read_with(cx, |ed, _| ed.images.boxes.borrow().get(&PIC).copied());
        assert_eq!(kept, Some(drawn), "{what}");
    });
}

/// A right-click anywhere on the drawn picture, and ⇧F10 with the caret on
/// it, open its menu; ⇧F10's at the middle of the picture.
#[gpui::test]
fn the_pictures_menu_opens_on_the_drawn_picture(cx: &mut TestAppContext) {
    each_picture(cx, "pic-menu-where", |what, ed, cx| {
        let drawn = frame(cx);
        let edge = gpui::px(4.);
        for p in [drawn.center(), gpui::point(drawn.left() + edge, drawn.top() + edge), gpui::point(drawn.right() - edge, drawn.bottom() - edge)] {
            cx.simulate_mouse_move(p, None, Modifiers::none());
            cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
            assert!(row(cx, "ctx-pic-open").is_some(), "{what}: a right-click at {p:?}");
            ed.update(cx, |ed, cx| ed.close_context_menu(cx));
            cx.run_until_parked();
        }
        ed.update_in(cx, |ed, window, cx| {
            ed.core.sel = Some(Sel::caret(Pos { block: PIC, offset: 0 }));
            ed.open_menu_from_keys(window, cx);
        });
        cx.run_until_parked();
        let first = row(cx, "ctx-pic-open").unwrap_or_else(|| panic!("{what}: ⇧F10 opens it"));
        let c = drawn.center();
        assert!((first.left() - c.x).abs() < gpui::px(24.) && (first.top() - c.y).abs() < gpui::px(24.), "{what}: {first:?} by {c:?}");
        ed.update(cx, |ed, cx| ed.close_context_menu(cx));
        cx.run_until_parked();
    });
}

/// A file dragged over the picture's upper half drops above it, over its
/// lower half below it, with the line in that gap.
#[gpui::test]
fn the_drop_line_goes_by_the_drawn_picture(cx: &mut TestAppContext) {
    each_picture(cx, "pic-drop", |what, ed, cx| {
        let drawn = frame(cx);
        let gap = |cx: &mut VisualTestContext, y| ed.read_with(cx, |ed, _| ed.drop_gap(gpui::point(drawn.center().x, y)).expect("a gap"));
        let (at, line) = gap(cx, drawn.top() + drawn.size.height / 4.);
        assert_eq!(at, 1, "{what}: above it");
        assert!(line.bottom() <= drawn.top(), "{what}: {line:?} above {drawn:?}");
        let (at, line) = gap(cx, drawn.bottom() - drawn.size.height / 4.);
        assert_eq!(at, 2, "{what}: below it");
        assert!(line.top() >= drawn.bottom(), "{what}: {line:?} below {drawn:?}");
    });
}

/// Replace… with a file that can't be stored: the picture stays as it was,
/// the notice says so and what to do, and the raw error is only in Copy
/// Details (brand round 3).
#[gpui::test]
fn a_replacement_that_cant_be_stored_says_so_plainly(cx: &mut TestAppContext) {
    let (_dir, _file, ed, cx) = with_cat(cx, "replace-fails", None);
    let before = ed.read_with(cx, |ed, _| ed.core.doc.blocks[1].kind.clone());
    let missing = std::env::temp_dir().join(format!("lsa-no-such-{}.png", std::process::id()));
    ed.update(cx, |ed, cx| ed.replace_picture_with(PIC, &missing, cx));
    let (kind, notice, details) = ed.read_with(cx, |ed, _| (ed.core.doc.blocks[1].kind.clone(), ed.notice.clone(), ed.notice_details.clone()));
    assert_eq!(kind, before, "as it was");
    assert_eq!(notice.as_deref(), Some("Couldn't replace the picture, so it's as it was. Try another file."));
    assert!(details.is_some_and(|d| !d.is_empty()), "the raw error in Copy Details");
}

/// Save As… that can't write: what to do, and the raw error for Copy
/// Details only.
#[test]
fn a_save_that_fails_says_what_to_do() {
    let e = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let (shown, details) = super::picture_menu::save_failed("picture", &e);
    assert_eq!(shown, "Couldn't save the picture. Choose another folder, then try again.");
    assert!(!shown.contains(&e.to_string()));
    assert!(details.contains(&e.to_string()), "{details}");
}
