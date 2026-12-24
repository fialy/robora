//! The editor's right-click (right-click-menus.md, "The editor").

use crate::editor::Editor;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::editor::vim::Mode;
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};

const P: BlockId = BlockId(1);

fn note() -> Document {
    let mut b = Block::new(P, BlockKind::Text);
    b.text = RichText::plain("Some quiet words to click on.");
    b.text.update_marks(19..24, |m| m.link = Some("https://example.org".into()));
    Document { blocks: vec![b], ..Document::default() }
}

fn open(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, note()));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

/// The middle of bytes `r` of the paragraph, in the window.
fn at(ed: &Entity<Editor>, cx: &mut VisualTestContext, r: std::ops::Range<usize>) -> gpui::Point<gpui::Pixels> {
    ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&P).expect("laid out").rects_for(r)[0].center())
}

fn right_click(cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// The pointer onto `p` first (the row's grip shows, a frame of its own),
/// so the frames after are the press's.
fn hover(cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.run_until_parked();
}

fn sel(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<Sel> {
    ed.read_with(cx, |ed, _| ed.core.sel)
}

/// On unselected text, the word under the pointer is selected (as in
/// TextEdit), so the menu's items act on it.
#[gpui::test]
fn a_right_click_on_a_word_selects_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8); // "quiet"
    right_click(cx, p);
    assert_eq!(sel(&ed, cx), Some(Sel { anchor: Pos { block: P, offset: 5 }, caret: Pos { block: P, offset: 10 } }));
    assert!(cx.debug_bounds("ctx-cut").is_some(), "the menu is open");
}

/// Inside the selection, the selection is kept.
#[gpui::test]
fn a_right_click_inside_the_selection_keeps_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let s = Sel { anchor: Pos { block: P, offset: 0 }, caret: Pos { block: P, offset: 16 } };
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(s);
        cx.notify();
    });
    cx.run_until_parked();
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    assert_eq!(sel(&ed, cx), Some(s));
}

// ---- on a link ----

const W: BlockId = BlockId(2);

/// A web link (bytes 19..24 of the first block) and, in a second block, a
/// note link on "the plan".
fn linked() -> Document {
    let mut doc = note();
    let mut w = Block::new(W, BlockKind::Text);
    w.text = RichText::plain("See the plan today.");
    let url = learning_skills_core::links::parse_wiki("abc-123").unwrap().0.url();
    w.text.update_marks(4..12, |m| m.link = Some(url.clone()));
    doc.blocks.push(w);
    doc
}

fn open_linked(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, linked()));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (ed, cx)
}

fn at_in(ed: &Entity<Editor>, cx: &mut VisualTestContext, b: BlockId, r: std::ops::Range<usize>) -> gpui::Point<gpui::Pixels> {
    ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&b).expect("laid out").rects_for(r)[0].center())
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

const LINK_ROWS: [&str; 6] = ["ctx-link-open", "ctx-link-open-tab", "ctx-link-open-right", "ctx-link-copy", "ctx-link-edit", "ctx-link-remove"];

/// On a note link: its rows, in order, above Cut.
#[gpui::test]
fn on_a_note_link_the_menu_starts_with_its_rows(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_linked(cx);
    let p = at_in(&ed, cx, W, 6..8);
    right_click(cx, p);
    let mut last = gpui::px(-1.);
    for id in LINK_ROWS.iter().chain(["ctx-cut"].iter()) {
        let b = row(cx, id).unwrap_or_else(|| panic!("{id} is shown"));
        assert!(b.top() > last, "{id} comes after the one before");
        last = b.top();
    }
}

/// Open, Open in new tab and Open to the right each open the note, in
/// their own way.
#[gpui::test]
fn the_open_rows_open_the_note(cx: &mut TestAppContext) {
    use crate::editor::{EditorEvent, LinkOpen};
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_linked(cx);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let s = seen.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::OpenSlug { target, how } = ev {
                s.borrow_mut().push((target.clone(), *how));
            }
        })
    });
    for id in ["ctx-link-open", "ctx-link-open-tab", "ctx-link-open-right"] {
        let p = at_in(&ed, cx, W, 6..8);
        right_click(cx, p);
        click_row(cx, id);
    }
    let got: Vec<LinkOpen> = seen.borrow().iter().map(|(_, h)| *h).collect();
    assert_eq!(got, [LinkOpen::Here, LinkOpen::Background, LinkOpen::ToTheRight]);
    assert!(seen.borrow().iter().all(|(t, _)| t == "abc-123"));
}

/// Copy link address puts the link on the clipboard; Remove link takes
/// the whole link off, as one step.
#[gpui::test]
fn copy_and_remove_a_web_link(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_linked(cx);
    let p = at(&ed, cx, 20..22);
    right_click(cx, p);
    assert!(row(cx, "ctx-link-open-tab").is_none(), "a web link doesn't open in a tab");
    click_row(cx, "ctx-link-copy");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("https://example.org"));
    let p = at(&ed, cx, 20..22);
    right_click(cx, p);
    click_row(cx, "ctx-link-remove");
    ed.read_with(cx, |ed, _| assert!(ed.core.doc.blocks[0].text.all_marks(0..29, |m| m.link.is_none()), "no link left"));
}

/// Edit link… opens the format bar's link field on the link.
#[gpui::test]
fn edit_link_opens_the_link_field(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_linked(cx);
    let p = at(&ed, cx, 20..22);
    right_click(cx, p);
    click_row(cx, "ctx-link-edit");
    ed.read_with(cx, |ed, _| {
        assert!(ed.format_bar.link.is_some(), "the link field is open");
        let s = ed.core.sel.expect("a selection");
        assert_eq!((s.anchor.offset.min(s.caret.offset), s.anchor.offset.max(s.caret.offset)), (19, 24), "on the whole link");
    });
}

// ---- Format ▸ ----

/// Opens Format ▸ by a click on its row (a click opens it at once).
fn open_format(cx: &mut VisualTestContext) {
    click_row(cx, "ctx-format");
    assert!(row(cx, "ctx-format-submenu").is_some(), "Format ▸ is open");
}

/// Format ▸ has the format bar's own items, in its order, then Turn into ▸.
#[gpui::test]
fn format_has_the_format_bars_items(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    assert!(row(cx, "ctx-cut").unwrap().top() < row(cx, "ctx-format").unwrap().top(), "Format comes after Cut");
    open_format(cx);
    let mut last = gpui::px(-1.);
    let ids: Vec<String> = super::format_bar::MARKS.iter().map(|m| format!("ctx-format-{}", m.name)).chain(["ctx-format-turn".to_string()]).collect();
    assert_eq!(ids.len(), 6);
    for id in &ids {
        let b = row(cx, id).unwrap_or_else(|| panic!("{id} is shown"));
        assert!(b.top() > last, "{id} in order");
        last = b.top();
    }
}

/// An item is ticked when the whole selection has it.
#[gpui::test]
fn a_mark_the_selection_has_is_ticked(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, _| ed.core.doc.blocks[0].text.update_marks(5..10, |m| m.bold = true));
    cx.run_until_parked();
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    open_format(cx);
    assert!(row(cx, "ctx-format-bold-checked").is_some(), "Bold is ticked");
    assert!(row(cx, "ctx-format-italic-checked").is_none(), "Italic isn't");
}

/// Picking an item formats the word under the pointer, and the menu closes.
#[gpui::test]
fn picking_italic_makes_the_word_italic(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    open_format(cx);
    click_row(cx, "ctx-format-italic");
    ed.read_with(cx, |ed, _| assert!(ed.core.doc.blocks[0].text.all_marks(5..10, |m| m.italic), "\"quiet\" is italic"));
    assert!(row(cx, "ctx-cut").is_none(), "the menu closed");
}

/// Turn into ▸ Heading 1 turns the block into a heading.
#[gpui::test]
fn turn_into_a_heading(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    open_format(cx);
    click_row(cx, "ctx-format-turn");
    assert!(row(cx, "ctx-format-turn-submenu").is_some(), "Turn into ▸ is open");
    click_row(cx, "ctx-turn-1");
    ed.read_with(cx, |ed, _| assert!(matches!(ed.core.doc.blocks[0].kind, BlockKind::Heading { level: 1 }), "{:?}", ed.core.doc.blocks[0].kind));
}

/// The keys reach Turn into ▸ too: → into Format, down to Turn into, →,
/// down, Return; ← closes only the deepest one.
#[gpui::test]
fn the_keys_reach_turn_into(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    // Lit by the pointer: from there, down to Format.
    for _ in 0..8 {
        if row(cx, "ctx-format-lit").is_some() {
            break;
        }
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("right");
    assert!(row(cx, "ctx-format-bold-lit").is_some(), "Bold lit");
    cx.simulate_keystrokes("t right");
    assert!(row(cx, "ctx-turn-0-lit").is_some(), "Text lit in Turn into");
    cx.simulate_keystrokes("left");
    assert!(row(cx, "ctx-format-turn-submenu").is_none() && row(cx, "ctx-format-submenu").is_some(), "← closed only Turn into");
    cx.simulate_keystrokes("right down enter");
    ed.read_with(cx, |ed, _| assert!(matches!(ed.core.doc.blocks[0].kind, BlockKind::Heading { level: 1 })));
}

/// Add Link… opens the link field on the word; on a link it gives way to
/// the link's own rows.
#[gpui::test]
fn add_link_opens_the_link_field(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 20..22);
    right_click(cx, p);
    assert!(row(cx, "ctx-add-link").is_none(), "not on a link");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    assert!(row(cx, "ctx-format").unwrap().top() < row(cx, "ctx-add-link").unwrap().top(), "after Format");
    click_row(cx, "ctx-add-link");
    ed.read_with(cx, |ed, _| assert!(ed.format_bar.link.is_some(), "the link field is open"));
}

// ---- the note's own rows ----

/// The rows the app gives the editor (the AI lock's) come last, after
/// Format and Add Link….
#[gpui::test]
fn the_notes_rows_come_last(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update(cx, |ed, _| {
        let rows: crate::editor::NoteMenu = std::rc::Rc::new(|_| {
            use gpui::IntoElement;
            vec![crate::design::menu::MenuItem::new("ctx-ai-lock", "Lock from AI").into_any_element()]
        });
        ed.note_menu = Some(rows);
    });
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    let lock = row(cx, "ctx-ai-lock").expect("the note's row is shown");
    assert!(lock.top() > row(cx, "ctx-add-link").unwrap().top(), "after Add Link…");
}

// ---- and the format bar ----

fn bar(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("format-bar").is_some()
}

fn menu(cx: &mut VisualTestContext) -> bool {
    row(cx, "ctx-cut").is_some()
}

/// Whether the bar was in any frame drawn since the last call. There must
/// have been one, or it says nothing.
fn bar_flashed(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    let frames = ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
    assert!(!frames.is_empty(), "something was drawn");
    frames.iter().any(|(bar, _)| *bar)
}

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    cx.run_until_parked();
}

fn note_has_the_keys(ed: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| ed.read(cx).focus.is_focused(window))
}

/// The note open with the keys in it, and Vim as `vim` says.
fn open_with_keys(cx: &mut TestAppContext, vim: Option<Mode>) -> (Entity<Editor>, &mut VisualTestContext) {
    let (ed, cx) = open(cx);
    cx.update(|window, cx| {
        let f = ed.read(cx).focus.clone();
        window.focus(&f, cx);
        ed.update(cx, |ed, cx| {
            ed.vim.on = vim.is_some();
            ed.vim.mode = vim.unwrap_or(Mode::Normal);
            ed.core.set_sel(Sel::caret(Pos { block: P, offset: 0 }));
            cx.notify();
        });
    });
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
    (ed, cx)
}

fn select(ed: &Entity<Editor>, cx: &mut VisualTestContext, a: usize, b: usize) -> Sel {
    let s = Sel { anchor: Pos { block: P, offset: a }, caret: Pos { block: P, offset: b } };
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(s);
        cx.notify();
    });
    cx.run_until_parked();
    s
}

const VIMS: [Option<Mode>; 3] = [None, Some(Mode::Normal), Some(Mode::Insert)];

/// A right-click on a word, a link, a misspelling, a space or past the
/// line's end: the format bar isn't in one single frame, from the press
/// to after the menu has closed, by Escape or by a click elsewhere.
#[gpui::test]
fn a_right_click_never_shows_the_format_bar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    for vim in VIMS {
        for what in ["word", "link", "misspelling", "space", "past the end"] {
            for by_click in [false, true] {
                let say = format!("{what}, Vim {vim:?}, closed by a click: {by_click}");
                let (ed, cx) = open_with_keys(cx, vim);
                if what == "misspelling" {
                    ed.update(cx, |ed, _| ed.mark_misspelt(P, 5..10));
                }
                let p = match what {
                    "link" => at(&ed, cx, 20..22),
                    "space" => at(&ed, cx, 4..5),
                    "past the end" => at(&ed, cx, 28..29) + point(px(60.), px(0.)),
                    _ => at(&ed, cx, 6..8),
                };
                right_click(cx, p);
                assert!(menu(cx), "{say}: the menu is open");
                assert_eq!(row(cx, "spell-learn").is_some(), what == "misspelling", "{say}");
                assert_eq!(row(cx, "ctx-link-open").is_some(), what == "link", "{say}");
                assert!(!bar_flashed(&ed, cx), "{say}: while it's open");
                if by_click {
                    cx.simulate_click(p + point(px(500.), px(0.)), Modifiers::none());
                    cx.run_until_parked();
                } else {
                    keys(cx, "escape");
                }
                assert!(!menu(cx), "{say}: closed");
                assert!(!bar_flashed(&ed, cx) && !bar(cx), "{say}: after it");
                assert!(note_has_the_keys(&ed, cx), "{say}: the keys are back in the note");
            }
        }
    }
}

/// Hiding it for the right-click's word doesn't last: the same word
/// selected by hand after that has its bar.
#[gpui::test]
fn the_same_word_selected_by_hand_later_has_the_bar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_with_keys(cx, None);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    keys(cx, "escape");
    let word = sel(&ed, cx).unwrap();
    assert_eq!((word.anchor.offset, word.caret.offset), (5, 10));
    select(&ed, cx, 0, 0);
    select(&ed, cx, 5, 10);
    assert!(bar(cx), "selected again, by hand");
}

/// Inside a selection he made: no bar while the menu is open, and it's
/// back once it's closed, with the selection kept.
#[gpui::test]
fn his_own_selection_gets_its_bar_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    // The whole word too: what the press would have selected itself.
    for (a, b) in [(0, 16), (5, 10), (10, 5)] {
        for f10 in [false, true] {
            let (ed, cx) = open_with_keys(cx, None);
            let s = select(&ed, cx, a, b);
            assert!(bar(cx));
            let p = at(&ed, cx, 6..8);
            hover(cx, p);
            ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
            if f10 {
                keys(cx, "shift-f10");
            } else {
                right_click(cx, p);
            }
            // (With the keys, a frame can be drawn before the key is
            // handled: his bar is rightly in that one.)
            let frames = ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
            let from = frames.iter().position(|(_, menu)| *menu).expect("drawn with the menu");
            assert!(f10 || from == 0);
            assert!(menu(cx) && !frames[from..].iter().any(|(bar, _)| *bar), "{a}..{b}, ⇧F10 {f10}: the menu alone");
            keys(cx, "escape");
            assert!(!menu(cx) && bar(cx), "{a}..{b}, ⇧F10 {f10}: the bar is back");
            assert_eq!(sel(&ed, cx), Some(s), "the selection is kept");
        }
    }
}

/// A link he had selected himself, from its end to its start: the press
/// selects it again, the other way round. It's still his.
#[gpui::test]
fn a_link_he_selected_backwards_gets_its_bar_back(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_with_keys(cx, None);
    select(&ed, cx, 24, 19);
    let p = at(&ed, cx, 20..22);
    right_click(cx, p);
    assert!(row(cx, "ctx-link-open").is_some() && !bar(cx));
    keys(cx, "escape");
    assert!(!menu(cx) && bar(cx));
}

/// ⇧F10 on a bare caret, as a right-click on its word.
#[gpui::test]
fn the_menu_from_the_keys_shows_no_bar(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open_with_keys(cx, None);
    select(&ed, cx, 7, 7);
    ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
    keys(cx, "shift-f10");
    assert!(menu(cx));
    keys(cx, "escape");
    assert!(!menu(cx) && !bar_flashed(&ed, cx) && !bar(cx));
}

/// A second right-click with the menu open: the new menu has the keys, no
/// bar shows, and Escape closes it.
#[gpui::test]
fn a_second_right_click_opens_a_menu_that_works(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    for own in [false, true] {
        let (ed, cx) = open_with_keys(cx, None);
        if own {
            select(&ed, cx, 0, 16);
            let p = at(&ed, cx, 6..8);
            hover(cx, p);
            ed.read_with(cx, |ed, _| ed.format_bar.frames.take());
        }
        for r in [6..8, 1..2, 6..8] {
            let p = at(&ed, cx, r);
            right_click(cx, p);
            assert!(menu(cx) && !bar_flashed(&ed, cx), "own {own}: the menu alone");
            assert!(!note_has_the_keys(&ed, cx), "own {own}: the menu has the keys");
        }
        let was = sel(&ed, cx);
        keys(cx, "escape");
        assert!(!menu(cx), "own {own}: one Escape closes it");
        assert_eq!((sel(&ed, cx), bar(cx)), (was, own), "own {own}: and does nothing else");
    }
}

/// The link field shows, wherever it's opened from: Add Link… after a
/// right-click on a word (whose bar stays away), Edit Link…, and Add Link…
/// on a selection whose bar Escape had hidden.
#[gpui::test]
fn the_link_field_shows_after_a_right_click_and_after_escape(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    for (what, r, item) in [("a word", 6..8, "ctx-add-link"), ("a link", 20..22, "ctx-link-edit"), ("hidden by Escape", 6..8, "ctx-add-link")] {
        let (ed, cx) = open_with_keys(cx, None);
        if what == "hidden by Escape" {
            select(&ed, cx, 0, 16);
            keys(cx, "escape");
            assert!(!bar(cx));
        }
        let p = at(&ed, cx, r);
        right_click(cx, p);
        click_row(cx, item);
        assert!(ed.read_with(cx, |ed, _| ed.format_bar.link.is_some()) && bar(cx), "{what}: the field is on screen");
        cx.simulate_input("https://example.com");
        keys(cx, "enter");
        ed.read_with(cx, |ed, _| {
            let m = ed.core.doc.blocks[0].text.marks_at_run(if what == "a link" { 20 } else { 6 });
            assert_eq!(m.link.as_deref(), Some("https://example.com"), "{what}: typed into, and applied");
        });
    }
}

/// With a Vim Visual selection (his reports on build 884): ⇧F10 opens the
/// menu from the keys as outside Vim, a right-click inside it keeps it,
/// and the menu's Ask About Selection is on for it.
#[gpui::test]
fn a_vim_visual_selection_is_the_menus_selection(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(Sel::caret(Pos { block: P, offset: 0 }));
        window.focus(&ed.focus, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("v l l l");
    cx.run_until_parked();
    let visual = sel(&ed, cx);
    assert_eq!(visual, Some(Sel { anchor: Pos { block: P, offset: 0 }, caret: Pos { block: P, offset: 4 } }));
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(cx.debug_bounds("ctx-cut").is_some(), "⇧F10 in Vim: the menu");
    assert!(ed.update(cx, |ed, cx| !ed.ask_selection_item(false, cx).is_disabled()), "Ask About Selection on");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let p = at(&ed, cx, 1..2);
    right_click(cx, p);
    assert!(cx.debug_bounds("ctx-cut").is_some(), "the right-click menu");
    assert_eq!(sel(&ed, cx), visual, "the Visual selection is kept");
    assert!(ed.update(cx, |ed, cx| !ed.ask_selection_item(false, cx).is_disabled()));
}

/// In an empty note (no blocks, or one empty paragraph), a right-click
/// anywhere in the editor opens its menu too (the owner, on 1094).
#[gpui::test]
fn a_right_click_in_an_empty_note_opens_the_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    for (what, doc) in [
        ("no blocks", Document::default()),
        ("one empty paragraph", Document { blocks: vec![Block::new(P, BlockKind::Text)], ..Document::default() }),
    ] {
        cx.update(|cx| {
            crate::editor::init(cx);
            crate::design::text_field::init(cx);
        });
        let (_ed, vcx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc));
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        // The middle of the window: the note's empty body.
        let size = vcx.update(|window, _| window.viewport_size());
        right_click(vcx, point(size.width / 2., size.height / 2.));
        assert!(menu(vcx), "{what}: the menu opens");
    }
}

/// The same in the app: a new, empty note open, a right-click low in its
/// pane (below the one empty line) opens the editor's menu.
#[gpui::test]
fn a_right_click_low_in_an_empty_notes_pane_opens_the_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, _a, cx) = crate::leader_keys_tests::open(cx, "ctx-empty-note");
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST empty", None).unwrap());
        ws.open(id, window, cx);
    });
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    let pane = ed.read_with(cx, |ed, _| ed.core.doc.blocks.len());
    let size = cx.update(|window, _| window.viewport_size());
    // Right of the sidebar, two thirds down: the empty note's pane.
    right_click(cx, point(size.width * 0.65, size.height * 0.66));
    assert!(menu(cx), "the menu opens ({pane} blocks)");
}

/// Copy Link to Block is greyed where there's no block to link to (a new,
/// empty note), and on where there is one (the researcher, on 1097).
#[gpui::test]
fn copy_link_to_block_is_greyed_with_no_block(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (_dir, ws, _a, cx) = crate::leader_keys_tests::open(cx, "ctx-block-link-empty");
    ws.update_in(cx, |ws, window, cx| {
        let id = ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST empty", None).unwrap());
        ws.open(id, window, cx);
    });
    cx.run_until_parked();
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    assert!(ed.update(cx, |ed, cx| ed.block_link_item(cx).is_disabled()), "greyed in an empty note");
    ed.update(cx, |ed, cx| {
        ed.set_doc_as_edit(note(), cx);
        let b = ed.core.doc.blocks[0].id;
        ed.core.set_sel(Sel::caret(Pos { block: b, offset: 0 }));
    });
    assert!(ed.update(cx, |ed, cx| !ed.block_link_item(cx).is_disabled()), "on with a block");
}

/// The menu's keys are the ones bound (Undo, Redo, the marks in
/// Format ▸): bind others and the rows follow; no key, no hint.
#[gpui::test]
fn the_menu_shows_the_keys_that_are_bound(cx: &mut TestAppContext) {
    use crate::design::menu::hint_shown;
    use crate::shortcuts_tests::drawn;
    let _look = crate::design::theme_tests::hold_look();
    let (ed, cx) = open(cx);
    let p = at(&ed, cx, 6..8);
    right_click(cx, p);
    let key = |cx: &mut VisualTestContext, a: &dyn gpui::Action| cx.update(|_, cx| crate::shortcuts::key_of(a, cx)).map(|k| k.to_string());
    let (undo, redo) = (key(cx, &crate::editor::Undo), key(cx, &crate::editor::Redo));
    assert!(undo.is_some() && redo.is_some());
    assert_eq!((hint_shown("ctx-undo"), hint_shown("ctx-redo")), (Some(undo), Some(redo)));
    ed.update(cx, |ed, cx| ed.close_menu(cx));
    cx.update(|_, cx| {
        cx.clear_key_bindings();
        cx.bind_keys([
            gpui::KeyBinding::new("ctrl-alt-u", crate::editor::Undo, Some("Editor")),
            gpui::KeyBinding::new("ctrl-alt-i", crate::editor::Italic, Some("Editor")),
            gpui::KeyBinding::new("ctrl-alt-l", crate::editor::AskAboutSelection, Some("Editor")),
        ]);
    });
    cx.run_until_parked();
    right_click(cx, p);
    assert_eq!((hint_shown("ctx-undo"), hint_shown("ctx-redo")), (Some(drawn("ctrl-alt-u")), Some(None)));
    let ask = ed.update(cx, |ed, cx| ed.ask_selection_item(false, cx).hint_text());
    assert_eq!(ask, drawn("ctrl-alt-l"), "Ask About Selection's key");
    open_format(cx);
    assert_eq!(hint_shown("ctx-format-italic"), Some(drawn("ctrl-alt-i")), "Italic shows a key the day it has one");
    assert_eq!(hint_shown("ctx-format-bold"), Some(None), "Bold has none now");
}
