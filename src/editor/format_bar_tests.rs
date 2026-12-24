//! The format bar over a selection (format-bar.md).

use super::{BAR_H, BlockKind, GAP, Mode, Sel, is_bold, link_target, place};
use crate::editor::Editor;
use gpui::{Entity, point, px, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, Document, Pos, RichText};

const PARA: BlockId = BlockId(1);
const CODE: BlockId = BlockId(2);

fn note() -> Document {
    let mut p = Block::new(PARA, BlockKind::Text);
    p.text = RichText::plain("Some words to format here.");
    let mut c = Block::new(CODE, BlockKind::Code { lang: None });
    c.text = RichText::plain("let x = 1;");
    let mut after = Block::new(BlockId(3), BlockKind::Text);
    after.text = RichText::plain("The line after.");
    Document { blocks: vec![p, c, after], ..Document::default() }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.update(|window, cx| {
        let f = ed.read(cx).focus.clone();
        window.focus(&f, cx);
    });
    cx.run_until_parked();
    (ed, cx)
}

fn select(ed: &Entity<Editor>, cx: &mut VisualTestContext, block: BlockId, a: usize, b: usize) {
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(Sel { anchor: Pos { block, offset: a }, caret: Pos { block, offset: b } });
        cx.notify();
    });
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("format-bar").is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    // The pointer comes to it first, as a real one would.
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn text_of(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> RichText {
    ed.read_with(cx, |ed, _| ed.core.doc.blocks[0].text.clone())
}

#[test]
fn it_goes_above_the_selection_or_below_when_theres_no_room() {
    let (at, below) = place(300., 300., 324., 0.);
    assert_eq!((at.x, at.y, below), (px(300.), px(300. - GAP - BAR_H), false));
    let (at, below) = place(300., 20., 44., 0.);
    assert_eq!((at.y, below), (px(44. + GAP), true), "at the top of the window: below");
    let (at, _) = place(-50., 300., 324., 0.);
    assert_eq!(at.x, px(4.), "kept inside the window's left edge");
}

#[test]
fn a_typed_address_is_the_link_and_nothing_typed_is_none() {
    assert_eq!(link_target(" https://example.com "), Some("https://example.com".into()));
    assert_eq!(link_target("   "), None);
}

#[test]
fn a_bare_address_gets_https_and_one_with_a_scheme_stays() {
    assert_eq!(link_target("example.com"), Some("https://example.com".into()));
    assert_eq!(link_target("www.example.com/a?b=1"), Some("https://www.example.com/a?b=1".into()));
    assert_eq!(link_target("localhost:3000/x.html"), Some("https://localhost:3000/x.html".into()), "a port isn't a scheme");
    for kept in ["https://example.com", "http://a.b", "mailto:me@example.com", "obsidian://open?x=1"] {
        assert_eq!(link_target(kept), Some(kept.into()), "{kept}");
    }
    assert_eq!(link_target("not an address"), Some("not an address".into()), "spaces: as typed");
    assert_eq!(link_target("nodot"), Some("nodot".into()), "no dot: as typed");
}

#[gpui::test]
fn it_shows_for_a_selection_and_not_for_a_caret_code_or_vim_normal(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    assert!(!shown(cx), "a caret");
    select(&ed, cx, PARA, 5, 10);
    assert!(shown(cx), "a selection");
    select(&ed, cx, CODE, 0, 3);
    assert!(!shown(cx), "in a code block");
    select(&ed, cx, PARA, 5, 10);
    // Vim Normal never keeps a selection (the editor makes it Visual), so
    // the rule itself: not in Normal.
    ed.update(cx, |ed, _| {
        ed.vim.on = true;
        ed.vim.mode = Mode::Normal;
        assert!(!ed.format_bar_wanted(true), "Vim Normal");
    });
}

#[gpui::test]
fn it_hides_while_dragging_and_shows_when_the_mouse_is_let_go(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let line = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&PARA).expect("laid out").bounds);
    let from = point(line.left() + px(2.), line.top() + px(8.));
    let to = point(line.left() + px(80.), line.top() + px(8.));
    let m = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: m, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: m, pressed_button: Some(MouseButton::Left) });
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "text selected");
    assert!(!shown(cx), "not while dragging");
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: m, click_count: 1 });
    cx.run_until_parked();
    assert!(shown(cx), "let go: it shows");
}

#[gpui::test]
fn bold_on_a_half_bold_selection_bolds_all_then_unbolds_as_cmd_b_does(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 0, 4);
    ed.update(cx, |ed, _| ed.core.toggle_mark(is_bold, |m, v| m.bold = v));
    select(&ed, cx, PARA, 0, 10);
    click(cx, "format-bar-bold");
    assert!(text_of(&ed, cx).all_marks(0..10, is_bold), "all of it bold");
    assert!(ed.read_with(cx, |ed, _| ed.core.has_mark(is_bold)), "the button shows as on");
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel), Some(Sel { anchor: Pos { block: PARA, offset: 0 }, caret: Pos { block: PARA, offset: 10 } }), "the selection stays");
    click(cx, "format-bar-italic");
    assert!(text_of(&ed, cx).all_marks(0..10, |m| m.bold && m.italic), "B then I");
    click(cx, "format-bar-bold");
    assert!(text_of(&ed, cx).all_marks(0..10, |m| !m.bold), "and B again takes it off");
    // One undo step per press, as with the keys.
    ed.update(cx, |ed, _| ed.core.undo());
    assert!(text_of(&ed, cx).all_marks(0..10, is_bold));
}

#[gpui::test]
fn turn_into_heading_2_changes_the_block_and_keeps_its_id(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 0, 4);
    click(cx, "format-bar-turn");
    click(cx, "format-bar-turn-2");
    ed.read_with(cx, |ed, _| {
        let b = &ed.core.doc.blocks[0];
        assert_eq!((b.id, &b.kind), (PARA, &BlockKind::Heading { level: 2 }));
    });
}

#[gpui::test]
fn the_link_field_applies_on_return_and_escape_changes_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 5, 10);
    click(cx, "format-bar-link");
    cx.simulate_input("https://example.com");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(text_of(&ed, cx).all_marks(0..26, |m| m.link.is_none()), "Escape: no link");
    assert!(ed.read_with(cx, |ed, _| ed.format_bar.link.is_none()), "the field closed");
    assert!(shown(cx), "and the bar is back, the selection kept");
    click(cx, "format-bar-link");
    cx.simulate_input("https://example.com");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let t = text_of(&ed, cx);
    assert!(t.all_marks(5..10, |m| m.link.as_deref() == Some("https://example.com")), "linked");
    assert!(t.all_marks(0..5, |m| m.link.is_none()));
    assert!(cx.update(|window, cx| ed.read(cx).focus.is_focused(window)), "the keys back in the note");
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.doc.blocks.len()), 3, "Return made no new paragraph");
}

#[gpui::test]
fn escape_hides_the_bar_and_keeps_the_selection(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 5, 10);
    assert!(shown(cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown(cx), "hidden");
    assert!(ed.read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "the selection stays");
    select(&ed, cx, PARA, 2, 12);
    assert!(shown(cx), "another selection shows it again");
}


#[gpui::test]
fn double_brackets_in_the_link_field_link_a_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let mut lib = learning_skills_core::Library::new();
    let id = lib.create_note("Spaced repetition".to_string(), None).unwrap();
    let slug = lib.slug(id).unwrap().to_string();
    crate::editor::wikilink::set_index(crate::editor::wikilink::LinkIndex::build(&lib, None));
    let url = learning_skills_core::links::NoteLink::parse_target(&slug).url();
    assert_eq!(link_target("[[Spaced repetition]]"), Some(url.clone()), "by its title");
    assert_eq!(link_target("[[nothing like it]]"), None, "a note that isn't there: nothing");
    // Typed in the field: the notes it matches are offered, and Return takes
    // the first.
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 5, 10);
    click(cx, "format-bar-link");
    cx.simulate_input("[[spaced");
    cx.run_until_parked();
    assert!(cx.debug_bounds("format-bar-note-0").is_some(), "the note is offered");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(text_of(&ed, cx).all_marks(5..10, |m| m.link.as_deref() == Some(url.as_str())));
}

fn bar(cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds("format-bar").expect("the bar shows")
}

/// The selection's first line's top, its last line's bottom, and its middle.
fn lines(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> (gpui::Pixels, gpui::Pixels, gpui::Pixels) {
    ed.read_with(cx, |ed, _| ed.format_bar_anchor().expect("laid out"))
}

/// It keeps `left` and is above the selection as drawn, or under it.
#[track_caller]
fn beside_the_lines(ed: &Entity<Editor>, left: gpui::Pixels, cx: &mut VisualTestContext) {
    let (b, (top, bottom, _)) = (bar(cx), lines(ed, cx));
    assert_eq!(b.left(), left);
    assert!((b.top() + px(BAR_H + GAP) - top).abs() < px(1.) || (b.top() - bottom - px(GAP)).abs() < px(1.), "{b:?} for lines {top:?} to {bottom:?}");
}

/// The width it's centred with is the one it has, so its first frame's
/// place is where it stays.
#[gpui::test]
fn its_first_place_is_the_one_it_keeps(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 5, 20);
    let at = bar(cx);
    assert_eq!(at.size.width, px(super::BAR_W));
    let (.., middle) = lines(&ed, cx);
    assert_eq!(at.center().x, middle);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(bar(cx), at);
}

/// Where it is stays the same while the same words are formatted, by
/// button, by key and undone. (The tests' letters are all as wide, bold or
/// not; a heading's are wider, below.)
#[gpui::test]
fn it_stays_where_it_is_while_you_format(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    for (a, b) in [(5, 20), (20, 5)] {
        select(&ed, cx, PARA, a, b);
        let at = bar(cx);
        for (button, key) in [("format-bar-bold", "cmd-b"), ("format-bar-italic", "cmd-i"), ("format-bar-underline", "cmd-u"), ("format-bar-code", "cmd-e")] {
            click(cx, button);
            assert_eq!(bar(cx), at, "{button}");
            cx.simulate_keystrokes("cmd-z");
            cx.run_until_parked();
            assert_eq!(bar(cx), at, "{button} undone");
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(bar(cx), at, "{key}");
        }
    }
}

/// A heading's letters are wider and its line is taller: the bar doesn't
/// move sideways, and it's at the lines as they are now, at once. Undone,
/// it's back.
#[gpui::test]
fn turned_into_a_heading_it_doesnt_slip_away(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    for (a, b) in [(5, 20), (20, 5)] {
        select(&ed, cx, PARA, a, b);
        let (at, before) = (bar(cx), lines(&ed, cx));
        for item in ["format-bar-turn-1", "format-bar-turn-2"] {
            click(cx, "format-bar-turn");
            assert_eq!(bar(cx).left(), at.left(), "its menu open");
            click(cx, item);
            assert_ne!(lines(&ed, cx).2, before.2, "{item}: the words moved");
            beside_the_lines(&ed, at.left(), cx);
        }
        cx.simulate_keystrokes("cmd-z cmd-z");
        cx.run_until_parked();
        assert_eq!((bar(cx), lines(&ed, cx)), (at, before), "undone");
    }
}

/// Another selection, the note in another width or text size, and the bar
/// back after being gone: a new place, over the middle of the words.
#[gpui::test]
fn another_selection_or_another_width_gives_it_a_new_place(cx: &mut TestAppContext) {
    use crate::editor::text::{Look, TextSize, look, set_look};
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let centred = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let (.., middle) = lines(&ed, cx);
        assert!((bar(cx).center().x - middle).abs() < px(1.), "{:?} over {middle:?}", bar(cx));
        beside_the_lines(&ed, bar(cx).left(), cx);
        bar(cx)
    };
    let turn = |cx: &mut VisualTestContext| {
        click(cx, "format-bar-turn");
        click(cx, "format-bar-turn-1");
    };
    select(&ed, cx, PARA, 5, 20);
    let first = centred(cx);
    select(&ed, cx, PARA, 10, 25);
    assert_ne!(centred(cx).left(), first.left(), "another selection");
    // Kept, off the middle, until the width, the size or a pause.
    turn(cx);
    cx.simulate_resize(gpui::size(px(700.), px(500.)));
    centred(cx);
    cx.simulate_keystrokes("cmd-z");
    let was = look();
    set_look(Look { size: TextSize::Large, ..was });
    ed.update(cx, |_, cx| cx.notify());
    centred(cx);
    set_look(was);
    ed.update(cx, |_, cx| cx.notify());
    centred(cx);
    turn(cx);
    let kept = bar(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown(cx));
    select(&ed, cx, PARA, 25, 25);
    select(&ed, cx, PARA, 10, 25);
    assert_ne!(centred(cx).left(), kept.left(), "back after being gone");
}

/// Over two lines, and in a note that scrolls: it goes along.
#[gpui::test]
fn it_goes_along_with_a_scroll(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, cx| {
        for i in 0..60 {
            let mut b = Block::new(BlockId(100 + i), BlockKind::Text);
            b.text = RichText::plain("SYNC TEST one more line of the note.");
            ed.core.doc.blocks.push(b);
        }
        cx.notify();
    });
    cx.run_until_parked();
    let sel = Sel { anchor: Pos { block: BlockId(105), offset: 9 }, caret: Pos { block: BlockId(106), offset: 4 } };
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(sel);
        cx.notify();
    });
    cx.run_until_parked();
    let before = bar(cx);
    beside_the_lines(&ed, before.left(), cx);
    click(cx, "format-bar-bold");
    assert_eq!(bar(cx), before);
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(60.), px(300.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-70.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!((before.top() - bar(cx).top() - px(70.)).abs() < px(1.), "{before:?} to {:?}", bar(cx));
    beside_the_lines(&ed, before.left(), cx);
}

/// A Vim Visual selection is the selection for the bar and the ⌘ keys,
/// as a mouse one is (his reports on build 884): v over "Some", then the
/// bar's Bold, ⌘B, ⌘C and ⌘X each take exactly that.
/// A Visual selection made with the keys has no bar (owner on 932): the
/// marks are the keys' (⌘B, ⇧F10), and ⌘B, ⌘C and ⌘X take just it.
#[gpui::test]
fn a_keyboard_visual_selection_has_no_bar_and_the_cmd_keys_take_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: PARA, offset: 0 }));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("v l l l");
    cx.run_until_parked();
    assert!(!shown(cx), "no bar over a Visual selection made with the keys");
    let bold = |ed: &Entity<Editor>, cx: &mut VisualTestContext, at: usize| text_of(ed, cx).marks_at_run(at).bold;
    cx.simulate_keystrokes("cmd-b");
    cx.run_until_parked();
    assert!(bold(&ed, cx, 1) && bold(&ed, cx, 3) && !bold(&ed, cx, 5), "⌘B: just \"Some\"");
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("Some"), "⌘C");
    cx.simulate_keystrokes("cmd-x");
    cx.run_until_parked();
    assert_eq!(text_of(&ed, cx).text, " words to format here.", "⌘X");
}

/// In Vim, a selection made with the mouse has its bar until a key
/// changes it; leaving Visual hides it, and a new Visual by the keys has
/// none.
#[gpui::test]
fn in_vim_a_mouse_selection_has_its_bar_until_a_key_changes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, cx| ed.set_vim(true, false, cx));
    cx.run_until_parked();
    let line = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&PARA).expect("laid out").bounds);
    let from = point(line.left() + px(2.), line.top() + px(8.));
    let to = point(line.left() + px(80.), line.top() + px(8.));
    let m = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: m, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: m, pressed_button: Some(MouseButton::Left) });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: m, click_count: 1 });
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.vim.is_visual()), "the mouse's selection is Visual");
    assert!(shown(cx), "a mouse selection: the bar");
    cx.simulate_keystrokes("l");
    cx.run_until_parked();
    assert!(!shown(cx), "stretched by a key: gone");
    assert!(ed.read_with(cx, |ed, _| ed.vim.is_visual()), "still in Visual");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!shown(cx), "out of Visual: gone");
    cx.simulate_keystrokes("v l");
    cx.run_until_parked();
    assert!(!shown(cx), "Visual again, by the keys: none");
}

/// Every key the bar and Format ▸ show for a mark is the one bound to
/// its own action, in and out of Vim: read from the bindings, so Bold
/// shows ⌘B and Italic ⌘I.
#[gpui::test]
fn every_key_the_bar_shows_is_bound_to_its_mark(cx: &mut TestAppContext) {
    cx.update(crate::editor::init);
    let mut shown = Vec::new();
    for m in super::MARKS {
        let action = match m.name {
            "bold" => "editor::Bold",
            "italic" => "editor::Italic",
            "underline" => "editor::Underline",
            "strikethrough" => "editor::Strike",
            _ => "editor::InlineCode",
        };
        assert_eq!((m.action)().name(), action, "{}", m.label);
        let key = cx.update(|cx| crate::shortcuts::key_of((m.action)().as_ref(), cx)).map(|k| k.to_string());
        shown.push((m.label, key.clone()));
        let Some(first) = cx.update(|cx| crate::shortcuts::first_binding((m.action)().as_ref(), cx)) else { continue };
        let strokes: Vec<gpui::Keystroke> = first.keystrokes().iter().map(|k| k.inner().clone()).collect();
        let bound: Vec<(String, String)> = cx.update(|cx| {
            cx.all_bindings_for_input(&strokes)
                .into_iter()
                .map(|b| (b.action().name().to_string(), b.predicate().map(|p| p.to_string()).unwrap_or_default()))
                .collect()
        });
        for context in ["Editor", crate::editor::vim::CONTEXT] {
            assert!(bound.iter().any(|(a, p)| a == action && p == context), "{} shows {key:?}, bound in {context}: {bound:?}", m.label);
        }
    }
    let key = |keys: &'static str| crate::shortcuts_tests::drawn(keys);
    assert_eq!(shown, [("Bold", key("cmd-b")), ("Italic", key("cmd-i")), ("Underline", key("cmd-u")), ("Strikethrough", key("cmd-shift-x")), ("Code", key("cmd-e"))]);
}


/// A scroll with the bar showing: the first frame drawn after it already
/// has the bar beside the lines. It was put by the last frame's layout,
/// one scroll behind, then moved a frame later (the trailing the owner
/// saw while a note still moved).
#[gpui::test]
fn the_first_frame_after_a_scroll_has_it_in_place(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, cx| {
        for i in 0..60 {
            let mut b = Block::new(BlockId(100 + i), BlockKind::Text);
            b.text = RichText::plain("SYNC TEST one more line of the note.");
            ed.core.doc.blocks.push(b);
        }
        cx.notify();
    });
    cx.run_until_parked();
    select(&ed, cx, BlockId(110), 0, 8);
    let before = bar(cx);
    for dy in [-70., -33.5, 41.] {
        ed.read_with(cx, |ed, _| ed.format_bar.placed.borrow_mut().clear());
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(60.), px(300.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        cx.run_until_parked();
        let placed = ed.read_with(cx, |ed, _| ed.format_bar.placed.borrow().clone());
        let last = bar(cx).top();
        assert!(!placed.is_empty(), "drawn after the scroll");
        assert!(placed.iter().all(|t| (*t - last).abs() < px(1.)), "scrolled {dy}: every frame's place {placed:?}, the last {last:?}");
        beside_the_lines(&ed, before.left(), cx);
    }
}

/// The bar waits for the button to go up, even when a move without the
/// button arrives mid-drag (a trackpad's tap-to-drag): the selection
/// ends there, as before, but no bar until the release.
#[gpui::test]
fn it_waits_for_the_button_to_go_up(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let line = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&PARA).expect("laid out").bounds);
    let from = point(line.left() + px(2.), line.top() + px(8.));
    let to = point(line.left() + px(80.), line.top() + px(8.));
    let m = Modifiers::none();
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: m, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: m, pressed_button: Some(MouseButton::Left) });
    cx.simulate_event(MouseMoveEvent { position: to, modifiers: m, pressed_button: None });
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "text selected");
    assert!(!shown(cx), "not before the button goes up");
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: m, click_count: 1 });
    cx.run_until_parked();
    assert!(shown(cx), "let go: it shows");
}

/// A quick press and release, with no frame drawn between them, and a
/// double click on a word: the bar shows after each. The window's
/// listener for the release comes only with a frame, so the note hears
/// the release too.
#[gpui::test]
fn a_quick_click_or_a_double_click_still_shows_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    select(&ed, cx, PARA, 0, 4);
    assert!(shown(cx));
    let line = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&PARA).expect("laid out").bounds);
    let at = point(line.left() + px(40.), line.top() + px(8.));
    let m = Modifiers::none();
    // A quick click: the selection becomes a caret; no frame between.
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: 1 });
    cx.run_until_parked();
    assert!(!ed.read_with(cx, |ed, _| ed.format_bar.pressed), "the release was heard");
    // A double click on a word: down, up, down, up.
    for n in [1, 2] {
        cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: n, first_mouse: false });
        cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: n });
    }
    cx.run_until_parked();
    assert!(ed.read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "a word selected");
    assert!(shown(cx), "the bar shows for the word");
}

/// A mark's tooltip on the bar shows the key bound to it, read from the
/// bindings: bind another to Italic and it shows.
#[gpui::test]
fn the_bars_tooltips_show_the_keys_that_are_bound(cx: &mut TestAppContext) {
    use crate::shortcuts_tests::{drawn, tip_of};
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    cx.update(|window, _| window.activate_window());
    select(&ed, cx, PARA, 5, 10);
    assert!(shown(cx));
    assert_eq!(tip_of(cx, "format-bar-bold"), ("Bold".to_string(), drawn("cmd-b")));
    assert_eq!(tip_of(cx, "format-bar-italic"), ("Italic".to_string(), drawn("cmd-i")));
    assert_eq!(tip_of(cx, "format-bar-link"), ("Link".to_string(), None));
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([gpui::KeyBinding::new("ctrl-alt-i", crate::editor::Italic, Some("Editor"))]);
    });
    ed.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(shown(cx));
    assert_eq!(tip_of(cx, "format-bar-italic"), ("Italic".to_string(), drawn("ctrl-alt-i")));
    assert_eq!(tip_of(cx, "format-bar-bold"), ("Bold".to_string(), None));
}
