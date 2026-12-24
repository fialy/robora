//! Links in a note: the pointing hand over them, a click follows, and in
//! Vim Normal Enter, gx and gd follow the link under the caret
//! (link-follow.md).

use crate::editor::{Editor, EditorEvent, LinkOpen};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use learning_skills_core::{Block, BlockId, BlockKind, Document, Pos, RichText, Sel};

const N: BlockId = BlockId(1);
const W: BlockId = BlockId(2);
const C: BlockId = BlockId(3);
const URL: &str = "https://example.org/a";

/// A note link on "the plan", a web address written out, and a code block
/// holding the same address.
fn doc() -> Document {
    let mut n = Block::new(N, BlockKind::Text);
    n.text = RichText::plain("See the plan today.");
    let url = learning_skills_core::links::parse_wiki("abc-123").unwrap().0.url();
    n.text.update_marks(4..12, |m| m.link = Some(url.clone()));
    let mut w = Block::new(W, BlockKind::Text);
    w.text = RichText::plain(format!("Read {URL} soon."));
    let mut c = Block::new(C, BlockKind::Code { lang: None });
    c.text = RichText::plain(URL);
    Document { blocks: vec![n, w, c], ..Document::default() }
}

fn open(vim: bool, cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext, std::rc::Rc<std::cell::RefCell<Vec<(String, LinkOpen)>>>) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, doc()));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(vim, false, cx);
        window.focus(&ed.focus, cx);
    });
    cx.run_until_parked();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let s = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::OpenSlug { target, how } = ev {
                s.borrow_mut().push((target.clone(), *how));
            }
        })
        .detach()
    });
    (ed, cx, seen)
}

/// The middle of bytes `r` of block `b`, in the window.
fn at(ed: &Entity<Editor>, cx: &mut VisualTestContext, b: BlockId, r: std::ops::Range<usize>) -> gpui::Point<gpui::Pixels> {
    ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&b).expect("laid out").rects_for(r)[0].center())
}

fn hand(ed: &Entity<Editor>, cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>) -> bool {
    cx.simulate_mouse_move(p, None, Modifiers::none());
    cx.run_until_parked();
    ed.read_with(cx, |ed, _| ed.pointing_hand())
}

#[gpui::test]
fn the_hand_over_links_only(cx: &mut TestAppContext) {
    let (ed, cx, _) = open(false, cx);
    let p = at(&ed, cx, N, 6..8);
    assert!(hand(&ed, cx, p), "a note link");
    let p = at(&ed, cx, W, 9..12);
    assert!(hand(&ed, cx, p), "a web address written out");
    let p = at(&ed, cx, N, 0..2);
    assert!(!hand(&ed, cx, p), "plain text");
    let p = at(&ed, cx, C, 9..12);
    assert!(!hand(&ed, cx, p), "code");
}

fn click(cx: &mut VisualTestContext, p: gpui::Point<gpui::Pixels>, m: Modifiers) {
    cx.simulate_mouse_move(p, None, m);
    cx.simulate_mouse_down(p, MouseButton::Left, m);
    cx.simulate_mouse_up(p, MouseButton::Left, m);
    cx.run_until_parked();
}

#[gpui::test]
fn a_click_follows_in_normal_editing_and_in_vim(cx: &mut TestAppContext) {
    for vim in [false, true] {
        let (ed, cx, seen) = open(vim, cx);
        let p = at(&ed, cx, N, 6..8);
        click(cx, p, Modifiers::none());
        assert_eq!(seen.borrow().last().cloned(), Some(("abc-123".to_string(), LinkOpen::Here)), "vim {vim}: here");
        click(cx, p, Modifiers::command());
        assert_eq!(seen.borrow().last().map(|s| s.1), Some(LinkOpen::Background), "vim {vim}: ⌘ a background tab");
        let p = at(&ed, cx, W, 9..12);
        click(cx, p, Modifiers::none());
        assert_eq!(cx.opened_url().as_deref(), Some(URL), "vim {vim}: the browser");
    }
}

#[gpui::test]
fn a_drag_across_a_link_selects_and_opens_nothing(cx: &mut TestAppContext) {
    let (ed, cx, seen) = open(false, cx);
    let (a, b) = (at(&ed, cx, N, 0..1), at(&ed, cx, N, 6..8));
    cx.simulate_mouse_move(b, None, Modifiers::none());
    cx.simulate_mouse_down(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(a, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(a, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(seen.borrow().is_empty());
    assert!(ed.read_with(cx, |ed, _| ed.core.sel.is_some_and(|s| !s.is_collapsed())), "selected");
}

fn caret(ed: &Entity<Editor>, cx: &mut VisualTestContext, block: BlockId, offset: usize) {
    ed.update(cx, |ed, cx| {
        ed.core.sel = Some(Sel::caret(Pos { block, offset }));
        cx.notify();
    });
    cx.run_until_parked();
}

#[gpui::test]
fn vim_enter_gx_and_gd_follow(cx: &mut TestAppContext) {
    let (ed, cx, seen) = open(true, cx);
    caret(&ed, cx, N, 6);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(seen.borrow().last().cloned(), Some(("abc-123".to_string(), LinkOpen::Here)), "Enter on a note link");
    caret(&ed, cx, W, 10);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some(URL), "Enter on a web address");
    caret(&ed, cx, N, 6);
    seen.borrow_mut().clear();
    cx.simulate_keystrokes("g x");
    cx.run_until_parked();
    assert_eq!(seen.borrow().len(), 1, "gx");
    cx.simulate_keystrokes("g d");
    cx.run_until_parked();
    assert_eq!(seen.borrow().len(), 2, "gd");
    // Off a link: down, as before.
    caret(&ed, cx, N, 1);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(seen.borrow().len(), 2);
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel.unwrap().caret.block), W, "Enter off a link moves down");
    // Insert: Enter splits the block.
    caret(&ed, cx, N, 6);
    cx.simulate_keystrokes("i enter");
    cx.run_until_parked();
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.doc.blocks.len()), 4, "Insert's Enter splits");
}

#[gpui::test]
fn the_shortcuts_page_lists_them(cx: &mut TestAppContext) {
    let rows = cx.update(|cx| crate::shortcuts::rows(cx));
    let follow = rows.iter().find(|r| r.name == "Follow the link under the caret (Vim Normal)").expect("listed");
    assert_eq!(follow.typed, ["enter", "g x", "g d"]);
    for name in ["Follow a link", "Open a note link in a new tab", "Open a note link to the right"] {
        assert!(rows.iter().any(|r| r.name == name), "{name}");
    }
}

/// Lines that are only a note link (a paragraph, a heading, a list item),
/// with empty line to their right; a wrapped paragraph
/// ending with one; a table cell that's only one.
fn link_lines() -> Document {
    let url = learning_skills_core::links::parse_wiki("abc-123").unwrap().0.url();
    let line = |id: u64, kind: BlockKind| {
        let mut b = Block::new(BlockId(id), kind);
        b.text = RichText::plain("SYNC TEST link target");
        b.text.update_marks(0..b.text.text.len(), |m| m.link = Some(url.clone()));
        b
    };
    // A paragraph that wraps and ends with the link.
    let filler = "Made-up words that run on long enough to wrap over more than one line in the note's column, and then end with ".repeat(2);
    let mut wrapped = Block::new(BlockId(14), BlockKind::Text);
    wrapped.text = RichText::plain(format!("{filler}SYNC TEST link target"));
    wrapped.text.update_marks(filler.len()..wrapped.text.text.len(), |m| m.link = Some(url.clone()));
    // A table whose first cell is only the link.
    let mut t = learning_skills_core::Table::empty(2, 2);
    for (i, c) in t.rows.iter_mut().flatten().enumerate() {
        *c = learning_skills_core::TableCell { text: RichText::plain(format!("cell {i}")), id: BlockId(30 + i as u64) };
    }
    t.rows[0][0].text = RichText::plain("SYNC TEST link");
    // A longer cell below, so the column leaves room right of the link.
    t.rows[1][0].text = RichText::plain("A longer made-up cell in the same column");
    let n = t.rows[0][0].text.text.len();
    t.rows[0][0].text.update_marks(0..n, |m| m.link = Some(url.clone()));
    let table = Block::new(BlockId(15), BlockKind::Table(t));
    Document {
        blocks: vec![line(11, BlockKind::Text), line(12, BlockKind::Heading { level: 2 }), line(13, BlockKind::Bullet), wrapped, table],
        ..Document::default()
    }
}

/// The owner, on 1016: "clicking left or right of the link block it still
/// opens it; the links should open when the mouse is on the text of the
/// link". A click beside a link's glyphs opens nothing and puts the caret
/// at the line's end (or start), as on any text; on the glyphs it opens.
#[gpui::test]
fn a_click_beside_a_link_places_the_caret_and_opens_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::editor::init(cx);
        crate::design::text_field::init(cx);
    });
    let (ed, cx) = cx.add_window_view(|_, cx| Editor::with_doc(cx, link_lines()));
    cx.update(|window, _| window.activate_window());
    ed.update_in(cx, |ed, window, cx| window.focus(&ed.focus, cx));
    cx.run_until_parked();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(0usize));
    let s = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::OpenSlug { .. } = ev {
                *s.borrow_mut() += 1;
            }
        })
        .detach()
    });
    let len = "SYNC TEST link target".len();
    let wrapped_len = ed.read_with(cx, |ed, _| ed.core.text_of(BlockId(14)).unwrap().text.len());
    // (where, the link's end, whether there's empty line left of it)
    let cases = [(BlockId(11), len, true), (BlockId(12), len, true), (BlockId(13), len, true), (BlockId(14), wrapped_len, false), (BlockId(30), "SYNC TEST link".len(), true)];
    for (b, end) in cases.iter().map(|&(b, e, _)| (b, e)) {
        let left = cases.iter().find(|c| c.0 == b).unwrap().2;
        let (first, last, right_edge) = ed.read_with(cx, |ed, _| {
            let cache = ed.text_cache.borrow();
            let l = cache.get(&b).expect("laid out");
            // A cell's text is as wide as its text: the column's edge is
            // the longer cell's below it.
            let edge = if b == BlockId(30) { cache.get(&BlockId(32)).expect("the cell below").bounds.right() } else { l.bounds.right() };
            (l.rects_for(0..1)[0], l.rects_for(end - 1..end)[0], edge)
        });
        // Right of the last glyph, on its line: 40 pt, or to just inside
        // the cell's edge.
        let x = (last.right() + gpui::px(40.)).min(right_edge - gpui::px(2.));
        assert!(x > last.right() + gpui::px(4.), "{b:?}: room right of the link");
        click(cx, gpui::point(x, last.center().y), Modifiers::none());
        assert_eq!(*seen.borrow(), 0, "{b:?}: a click right of the link opens nothing");
        assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel), Some(Sel::caret(Pos { block: b, offset: end })), "{b:?}: the caret after the link");
        if left {
            // Just left of the first glyph.
            click(cx, gpui::point(first.left() - gpui::px(3.), first.center().y), Modifiers::none());
            assert_eq!(*seen.borrow(), 0, "{b:?}: a click left of the link opens nothing");
        }
        // On the glyphs: it opens.
        click(cx, last.center(), Modifiers::none());
        assert_eq!(*seen.borrow(), 1, "{b:?}: a click on the link's text opens it");
        *seen.borrow_mut() = 0;
    }
}
