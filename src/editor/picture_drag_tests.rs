//! A picture dragged by itself (picture-drag.md): the grip's `BlockDrag`,
//! started from the picture's body after 4 px; a shorter press is a
//! click, a handle resizes, a read-only note doesn't move.

use crate::editor::Editor;
use crate::editor::image;
use gpui::{Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, Document, RichText};

const PIC: BlockId = BlockId(2);

fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::new(300, 120).write_to(&mut out, ::image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn text(id: u64) -> Block {
    let mut b = Block::new(BlockId(id), BlockKind::Text);
    b.text = RichText::plain(format!("SYNC TEST {id}"));
    b
}

/// Text 1, the picture (2), text 3, 4 and 5, in a test library.
fn open<'a>(cx: &'a mut TestAppContext, name: &str, width: Option<f32>) -> (crate::persistence::TestDir, Entity<Editor>, &'a mut VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    let src = image::store_image(&png(), "png", Some("drag")).unwrap();
    let pic = Block::new(PIC, BlockKind::Image { src, alt: None, width });
    let doc = Document { blocks: vec![text(1), pic, text(3), text(4), text(5)], ..Document::default() };
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| window.focus(&ed.focus, cx));
    cx.run_until_parked();
    (dir, ed, cx)
}

fn ids(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<u64> {
    ed.read_with(cx, |ed, _| ed.core.doc.blocks.iter().map(|b| b.id.0).collect())
}

fn frame(cx: &mut VisualTestContext) -> gpui::Bounds<Pixels> {
    cx.debug_bounds("picture-frame-2").expect("the picture was drawn")
}

fn row(cx: &mut VisualTestContext, ix: usize) -> gpui::Bounds<Pixels> {
    cx.debug_bounds(Box::leak(format!("editor-row-{ix}").into_boxed_str())).unwrap_or_else(|| panic!("no row {ix}"))
}

fn width(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<f32> {
    ed.read_with(cx, |ed, _| match &ed.core.doc.blocks.iter().find(|b| b.id == PIC).unwrap().kind {
        BlockKind::Image { width, .. } => *width,
        _ => None,
    })
}

fn press(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_event(MouseMoveEvent { position: p, modifiers: Modifiers::none(), pressed_button: None });
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    cx.run_until_parked();
}

/// Held, through a few steps to `p` (as a hand moves).
fn move_to(cx: &mut VisualTestContext, from: Point<Pixels>, p: Point<Pixels>) {
    for i in 1..=4 {
        let at = from + (p - from) * (i as f32 / 4.);
        cx.simulate_event(MouseMoveEvent { position: at, modifiers: Modifiers::none(), pressed_button: Some(MouseButton::Left) });
        cx.run_until_parked();
    }
}

fn release(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
}

#[gpui::test]
fn a_picture_dragged_by_its_body_moves_down_two_blocks_in_one_undo_step(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-drag", None);
    let from = frame(cx).center();
    // After blocks 3 and 4: the gap before block 5 (list row 5).
    let r = row(cx, 5);
    let to = point(r.center().x, r.top() + px(3.));
    press(cx, from);
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_some(), "the grip's drop line");
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5], "nothing moves before letting go");
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 3, 4, 2, 5]);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5], "one ⌘Z puts it back");
}

#[gpui::test]
fn a_press_moved_under_4_px_selects_the_picture_and_moves_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-click", None);
    let from = frame(cx).center();
    let to = from + point(px(0.), px(3.));
    press(cx, from);
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_none(), "no drop line under 4 px");
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5]);
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel.map(|s| s.caret.block)), Some(PIC), "selected, as a click does");
    assert!(!ed.update(cx, |ed, _| ed.core.undo()), "no undo step");
}

#[gpui::test]
fn a_drag_from_a_resize_handle_resizes_and_moves_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-resize", Some(300.));
    let f = frame(cx);
    // On the handle, inside the picture (the handle straddles its edge).
    let from = point(f.right() - px(1.), f.center().y);
    let r = row(cx, 5);
    let to = point(from.x - px(60.), r.top() + px(3.));
    press(cx, from);
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_none(), "a resize, not a move");
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5]);
    assert!(width(&ed, cx).is_some_and(|w| w < 300.), "{:?}", width(&ed, cx));
}

#[gpui::test]
fn on_a_read_only_note_a_picture_doesnt_move(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-read-only", None);
    ed.update(cx, |ed, cx| {
        ed.read_only = true;
        cx.notify();
    });
    cx.run_until_parked();
    // A read-only editor doesn't mark its rows: well below the picture.
    let f = frame(cx);
    let from = f.center();
    let to = point(from.x, f.bottom() + px(90.));
    press(cx, from);
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_none());
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5]);
}

/// With a modifier held (⇧ extends a selection), the press is the
/// editor's alone: the picture doesn't move.
#[gpui::test]
fn a_press_with_a_modifier_doesnt_drag_the_picture(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-modifier", None);
    let from = frame(cx).center();
    let r = row(cx, 5);
    let to = point(r.center().x, r.top() + px(3.));
    let shift = Modifiers { shift: true, ..Modifiers::none() };
    cx.simulate_event(MouseMoveEvent { position: from, modifiers: shift, pressed_button: None });
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: shift, click_count: 1, first_mouse: false });
    cx.run_until_parked();
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_none());
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5]);
}

/// The switch off (block-drag-switch.md): no grip on hover and a picture
/// doesn't drag; on again, both work.
#[gpui::test]
fn with_block_drag_off_there_is_no_grip_and_a_picture_doesnt_drag(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-switch", None);
    ed.update(cx, |ed, cx| ed.set_block_drag(false, cx));
    cx.run_until_parked();
    let r = row(cx, 3);
    cx.simulate_event(MouseMoveEvent { position: r.center(), modifiers: Modifiers::none(), pressed_button: None });
    cx.run_until_parked();
    assert!(cx.debug_bounds("block-grip-2").is_none(), "no grip");
    let from = frame(cx).center();
    let to = { let r = row(cx, 5); point(r.center().x, r.top() + px(3.)) };
    press(cx, from);
    move_to(cx, from, to);
    assert!(cx.debug_bounds("drop-line").is_none());
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 2, 3, 4, 5], "nothing moved");
    // On again: the grip shows, and the picture drags.
    ed.update(cx, |ed, cx| ed.set_block_drag(true, cx));
    cx.run_until_parked();
    let r = row(cx, 3);
    cx.simulate_event(MouseMoveEvent { position: r.center(), modifiers: Modifiers::none(), pressed_button: None });
    cx.run_until_parked();
    assert!(cx.debug_bounds("block-grip-2").is_some(), "the grip");
    let from = frame(cx).center();
    press(cx, from);
    move_to(cx, from, to);
    release(cx, to);
    assert_eq!(ids(&ed, cx), [1, 3, 4, 2, 5]);
}

/// ⌥↓ moves a block with the switch off: it's only about dragging.
#[gpui::test]
fn with_block_drag_off_option_down_still_moves_a_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ed, cx) = open(cx, "picture-switch-keys", None);
    ed.update(cx, |ed, cx| {
        ed.set_block_drag(false, cx);
        let at = learning_skills_core::Pos { block: BlockId(3), offset: 0 };
        ed.core.sel = Some(learning_skills_core::Sel { anchor: at, caret: at });
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-down");
    assert_eq!(ids(&ed, cx), [1, 2, 4, 3, 5]);
}

/// "Drag Blocks to Move Them" off in Settings: every open note in the
/// window at once, the split pane's too, and it's saved for the next
/// start (block-drag-switch.md).
#[gpui::test]
fn the_block_drag_switch_reaches_every_open_note_at_once(cx: &mut TestAppContext) {
    use crate::settings::Change;
    use crate::settings_overlay::SettingsHost;
    let _look = crate::design::theme_tests::hold_look();
    let _dir = crate::persistence::TestDir::new("block-drag-switch");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(crate::app::Workspace::new_in);
    let one = crate::recording::tests::note(&ws, "SYNC TEST one", cx);
    let two = crate::recording::tests::note(&ws, "SYNC TEST two", cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(one, window, cx);
        ws.split_with(two, crate::app::panes::Side::Right, window, cx);
    });
    cx.run_until_parked();
    let all_on = |ws: &Entity<crate::app::Workspace>, cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, cx| {
            assert_eq!(ws.panes.parked.len(), 1, "two panes");
            std::iter::once(&ws.editor).chain(ws.panes.parked.values().map(|p| &p.editor)).map(|e| e.read(cx).drags_blocks()).collect::<Vec<_>>()
        })
    };
    assert_eq!(all_on(&ws, cx), [true, true]);
    ws.update_in(cx, |ws, window, cx| { ws.store_setting(&Change::BlockDrag(false), window, cx); });
    assert_eq!(all_on(&ws, cx), [false, false], "both panes at once");
    assert_eq!(crate::persistence::read_meta(crate::editor::BLOCK_DRAG_KEY).as_deref(), Some("0"));
    // A note opened from now on starts with it off.
    let fresh = ws.update(cx, |_, cx| crate::app::Workspace::new_editor(Default::default(), cx));
    assert!(!fresh.read_with(cx, |ed, _| ed.drags_blocks()));
}
