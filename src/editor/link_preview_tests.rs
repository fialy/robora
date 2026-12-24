//! The note link's hover preview (`link-preview.md`), on made-up notes.

use super::*;
use crate::app::Workspace;
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use learning_skills_core::{BlockId, DocId};
use serde_json::json;

/// A made-up note with every block kind, and a heading far down.
fn target_markdown() -> String {
    let mut md = String::from(
        "# Top heading\n\nA paragraph with **bold**, *italic* and a [web link](https://example.org).\n\n- a bullet\n- another\n\n1. one\n2. two\n\n- [ ] a task\n- [x] done\n\n> a quote\n\n```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\n",
    );
    for i in 0..40 {
        md.push_str(&format!("Filler paragraph {i}.\n\n"));
    }
    md.push_str("## Far heading\n\nUnder the far heading.\n\n");
    for i in 0..30 {
        md.push_str(&format!("After the heading {i}.\n\n"));
    }
    md
}

struct Notes {
    target: DocId,
    source: DocId,
}

fn create(ws: &Entity<Workspace>, title: &str, md: &str, cx: &mut VisualTestContext) -> (DocId, String) {
    let r = ws.update(cx, |ws, cx| ws.apply_tool_call("create_note", &json!({ "title": title, "markdown": md }), crate::mcp::Asked::No, cx));
    let Ok(crate::mcp::Outcome::Done(parts)) = r else { panic!("create_note: {:?}", r.map(|_| ())) };
    let v: serde_json::Value = serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap();
    (DocId(v["id"].as_u64().unwrap()), v["slug"].as_str().unwrap().to_string())
}

/// A window with the source note open: a link to the target, one to its
/// far heading, and a web link.
fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workspace>, &'a mut VisualTestContext, crate::persistence::TestDir, Notes) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let (target, slug) = create(&ws, "SYNC TEST preview target", &target_markdown(), cx);
    let src_md = format!("See [[{slug}]] first.\n\nThen [[{slug}#Far heading]] there.\n\nAnd [a site](https://example.org) too.\n");
    let (source, _) = create(&ws, "SYNC TEST preview source", &src_md, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(source, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    LOADS.set(0);
    (ws, cx, dir, Notes { target, source })
}

fn editor(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Editor> {
    ws.read_with(cx, |ws, _| ws.editor.clone())
}

/// The block and the text range of the `n`th link (0: the note, 1: the
/// heading, 2: the web link).
fn link(ws: &Entity<Workspace>, n: usize, cx: &mut VisualTestContext) -> (BlockId, std::ops::Range<usize>) {
    let ed = editor(ws, cx);
    ed.read_with(cx, |ed, _| {
        let mut found = Vec::new();
        for b in &ed.core.doc.blocks {
            for (r, m) in b.text.spans() {
                if m.link.is_some() {
                    found.push((b.id, r.clone()));
                }
            }
        }
        found.get(n).cloned().unwrap_or_else(|| panic!("link {n} of {found:?}"))
    })
}

/// The middle of link `n`, in the window.
fn over(ws: &Entity<Workspace>, n: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    let (block, r) = link(ws, n, cx);
    let ed = editor(ws, cx);
    ed.read_with(cx, |ed, _| {
        let cache = ed.text_cache.borrow();
        let l = cache.get(&block).expect("laid out");
        let mid = (r.start + r.end) / 2;
        l.rects_for(mid..mid + 1)[0].center()
    })
}

fn hover(ws: &Entity<Workspace>, n: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    let at = over(ws, n, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    at
}

fn wait(d: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
}

fn panel(cx: &mut VisualTestContext) -> Option<gpui::Bounds<Pixels>> {
    cx.debug_bounds("link-preview")
}

fn view(cx: &mut VisualTestContext) -> Entity<Editor> {
    cx.update(|window, cx| state(window, cx).view.clone()).expect("the preview's editor")
}

fn blocks_of(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> Vec<learning_skills_core::Block> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).get(id).unwrap().blocks.clone())
}

/// Past the delay, the linked note itself, as the editor draws it, with
/// every block kind, and the tooltip gone. Before it, nothing is read.
#[gpui::test]
fn hovering_a_note_link_shows_the_note_after_the_delay(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-hover");
    hover(&ws, 0, cx);
    wait(DELAY / 2, cx);
    assert_eq!(LOADS.get(), 0, "nothing read before the delay");
    assert!(panel(cx).is_none());
    assert!(editor(&ws, cx).read_with(cx, |ed, _| ed.link_hover.is_some()), "the link is hovered meanwhile (no tip: the preview shows it)");
    wait(DELAY, cx);
    assert_eq!(LOADS.get(), 1, "read once, after the delay");
    let p = panel(cx).expect("the preview is drawn");
    assert!((f32::from(p.size.width) - WIDTH).abs() < 1. && (f32::from(p.size.height) - HEIGHT).abs() < 1., "{p:?}");
    let want = blocks_of(&ws, notes.target, cx);
    let shown = view(cx).read_with(cx, |ed, _| ed.core.doc.blocks.clone());
    assert_eq!(shown, want, "the note itself, every block");
    let kinds: std::collections::HashSet<String> = want.iter().map(|b| format!("{:?}", std::mem::discriminant(&b.kind))).collect();
    assert!(kinds.len() >= 7, "a note with every kind: {kinds:?}");
    // The tooltip isn't drawn while it's open.
    let tip = cx.update(|window, cx| showing(window, cx));
    assert!(tip);
    assert!(cx.debug_bounds("link-preview-title").is_some());
    let _ = notes.source;
}

/// From the link into the panel it stays; off both it closes, after the
/// grace time.
#[gpui::test]
fn the_pointer_can_move_into_it_and_leaving_both_closes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-stay");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let p = panel(cx).expect("open");
    cx.simulate_mouse_move(p.center(), None, Modifiers::none());
    cx.run_until_parked();
    wait(GRACE * 3, cx);
    assert!(panel(cx).is_some(), "over the panel it stays");
    // Away from both: the window's corner.
    cx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
    cx.run_until_parked();
    wait(GRACE * 3, cx);
    assert!(panel(cx).is_none(), "off both, it closes");
}

/// Escape closes it, and the link under the pointer doesn't open it
/// again until the pointer leaves it.
#[gpui::test]
fn escape_closes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-escape");
    let at = hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "Escape closes it");
    cx.simulate_mouse_move(at + point(px(1.), px(0.)), None, Modifiers::none());
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_none(), "not again on the same link");
}

/// Scrolling the note behind closes it.
#[gpui::test]
fn scrolling_the_note_behind_closes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-scroll");
    let at = hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    // Over the note, away from the panel (above the link).
    let behind = point(at.x, at.y - px(30.));
    cx.simulate_event(gpui::ScrollEvent { position: behind, delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))), ..Default::default() });
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "the note behind scrolled: closed");
}

/// A link to a heading opens the preview at that heading.
#[gpui::test]
fn a_heading_link_opens_it_at_the_heading(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-heading");
    hover(&ws, 1, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    let i = blocks_of(&ws, notes.target, cx).iter().position(|b| b.text.text == "Far heading").expect("the heading");
    let top = view(cx).read_with(cx, |ed, _| ed.list.logical_scroll_top());
    assert_eq!(top.item_ix, i + 1, "scrolled to the heading's row");
}

/// A web link keeps its tooltip, the address; nothing is read or fetched
/// and no preview opens. K on it shows the address in a small card.
#[gpui::test]
fn a_web_link_keeps_its_address_and_nothing_is_fetched(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-web");
    hover(&ws, 2, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_none(), "no preview for a web page");
    assert_eq!(editor(&ws, cx).read_with(cx, |ed, _| ed.link_hover.clone().map(|(u, _)| u)).as_deref(), Some("https://example.org"));
    // K on it: the address in a small card, still nothing read.
    let (block, r) = link(&ws, 2, cx);
    let ed = editor(&ws, cx);
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: r.start + 1 }));
        ed.focus.focus(window, cx);
    });
    cx.simulate_keystrokes("shift-k");
    cx.run_until_parked();
    let p = panel(cx).expect("the address card");
    assert!(f32::from(p.size.height) < 60., "small: {p:?}");
    assert_eq!(LOADS.get(), 0, "nothing read or fetched");
}

/// Vim Normal: K on a note link opens it at once; j and ⌃D scroll it, k
/// and ⌃U back; Escape closes it and the keys are the note's again.
#[gpui::test]
fn vim_k_opens_it_and_j_k_scroll_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-vim");
    let (block, r) = link(&ws, 0, cx);
    let ed = editor(&ws, cx);
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: r.start + 1 }));
        ed.focus.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-k");
    cx.run_until_parked();
    assert!(panel(cx).is_some(), "K opens it, no delay");
    assert_eq!(LOADS.get(), 1);
    let scrolled = |cx: &mut VisualTestContext| {
        let v = view(cx);
        v.read_with(cx, |ed, _| {
            let t = ed.list.logical_scroll_top();
            (t.item_ix, f32::from(t.offset_in_item))
        })
    };
    let start = scrolled(cx);
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    let after_j = scrolled(cx);
    assert!(after_j > start, "j scrolls it: {start:?} → {after_j:?}");
    cx.simulate_keystrokes("ctrl-d");
    cx.run_until_parked();
    let after_d = scrolled(cx);
    assert!(after_d > after_j, "⌃D further: {after_d:?}");
    cx.simulate_keystrokes("ctrl-u");
    cx.run_until_parked();
    assert!(scrolled(cx) < after_d, "⌃U back");
    let caret = ed.read_with(cx, |ed, _| ed.core.sel);
    assert_eq!(ed.read_with(cx, |ed, _| ed.core.sel), caret, "the note's caret didn't move");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "Escape closes it");
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert_ne!(ed.read_with(cx, |ed, _| ed.core.sel), caret, "j is the note's again");
}

/// Opened by hovering, it doesn't take the keys: the pointer may just be
/// resting on a link while he types. In Vim, j moves the note's caret and
/// closes it.
#[gpui::test]
fn a_hover_opened_preview_leaves_vim_keys_to_the_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-hover-vim");
    let ed = editor(&ws, cx);
    let (block, _) = link(&ws, 0, cx);
    ed.update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: 0 }));
        ed.focus.focus(window, cx);
    });
    cx.run_until_parked();
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    let caret = ed.read_with(cx, |ed, _| ed.core.sel);
    let top = view(cx).read_with(cx, |ed, _| ed.list.logical_scroll_top());
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "a key closes it");
    assert_ne!(ed.read_with(cx, |ed, _| ed.core.sel), caret, "j moved the note's caret");
    assert_eq!(view(cx).read_with(cx, |ed, _| ed.list.logical_scroll_top()), top, "the preview didn't scroll");
}

/// Without Vim, too: a letter typed goes into the note and closes it; a
/// modifier alone doesn't.
#[gpui::test]
fn a_hover_opened_preview_closes_on_typing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-hover-type");
    let ed = editor(&ws, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    cx.simulate_modifiers_change(Modifiers::shift());
    cx.simulate_modifiers_change(Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_some(), "a modifier alone keeps it");
    let before = ed.read_with(cx, |ed, _| ed.core.doc.blocks.iter().map(|b| b.text.text.clone()).collect::<String>());
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "typing closes it");
    let after = ed.read_with(cx, |ed, _| ed.core.doc.blocks.iter().map(|b| b.text.text.clone()).collect::<String>());
    assert_eq!(after.len(), before.len() + 1, "the letter went into the note");
}

fn scroll_at(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))), ..Default::default() });
    cx.run_until_parked();
}

/// Crash of build 998: a scroll through the window over the editor, with
/// no preview at all, does nothing (every scroll event of every editor
/// reaches the preview's hook).
#[gpui::test]
fn scrolling_the_note_with_no_preview_is_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-scroll-none");
    let at = over(&ws, 0, cx);
    for _ in 0..5 {
        scroll_at(at, cx);
    }
    assert!(panel(cx).is_none());
    // After one was open and closed, too.
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    scroll_at(at, cx);
    assert!(panel(cx).is_none());
}

/// Crash of build 998: the preview is an editor too; scrolling inside it
/// scrolls it and doesn't touch it from inside its own update.
#[gpui::test]
fn scrolling_inside_the_preview_scrolls_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-scroll-inside");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let p = panel(cx).expect("open");
    let inside = point(p.center().x, p.bottom() - px(40.));
    cx.simulate_mouse_move(inside, None, Modifiers::none());
    cx.run_until_parked();
    for _ in 0..3 {
        scroll_at(inside, cx);
    }
    assert!(panel(cx).is_some(), "still open");
    let top = view(cx).read_with(cx, |ed, _| ed.list.logical_scroll_top());
    assert!(top.item_ix > 0 || f32::from(top.offset_in_item) > 0., "it scrolled: {top:?}");
}

/// Clicking inside the preview, then keys and Escape: the note's, and
/// nothing updates the preview from inside itself.
#[gpui::test]
fn clicking_inside_then_keys(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-click-inside");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let p = panel(cx).expect("open");
    let inside = point(p.center().x, p.bottom() - px(40.));
    cx.simulate_mouse_move(inside, None, Modifiers::none());
    cx.simulate_click(inside, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("j x");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    scroll_at(inside, cx);
    // In Vim too, from the first note again.
    ws.update_in(cx, |ws, window, cx| ws.open(notes.source, window, cx));
    cx.run_until_parked();
    let ed = editor(&ws, cx);
    ed.update_in(cx, |ed, _, cx| ed.set_vim(true, false, cx));
    hover(&ws, 1, cx);
    wait(DELAY * 2, cx);
    if let Some(p) = panel(cx) {
        cx.simulate_click(point(p.center().x, p.bottom() - px(40.)), Modifiers::none());
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("j k shift-k escape");
    cx.run_until_parked();
}

/// Another note opened behind it closes it.
#[gpui::test]
fn another_note_behind_closes_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-switch");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    let t = notes.target;
    ws.update_in(cx, |ws, window, cx| ws.open(t, window, cx));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "another note there: closed");
    assert!(!cx.update(|w, cx| showing(w, cx)));
}

/// The title opens the note, and the preview closes.
#[gpui::test]
fn the_title_opens_the_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-title");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let b = cx.debug_bounds("link-preview-title").expect("the title");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.target));
}

/// A second link hovered while one is open (above it: the card covers
/// what is below) shows the second.
#[gpui::test]
fn a_second_link_replaces_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-second");
    hover(&ws, 1, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    assert_eq!(LOADS.get(), 2, "the second one read");
}

/// "Preview" in a note link's right-click menu opens it at once.
#[gpui::test]
fn preview_in_the_links_menu(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-menu");
    let at = over(&ws, 0, cx);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let b = cx.debug_bounds("ctx-link-preview").expect("a note link's menu has Preview");
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_some(), "Preview opens it");
}

/// The Shortcuts page lists its keys.
#[gpui::test]
fn its_keys_are_on_the_shortcuts_page(cx: &mut TestAppContext) {
    let _ = cx;
    let rows = shortcut_rows();
    assert!(rows.iter().any(|r| r.keys == ["K"] && r.name.contains("Preview")));
    assert!(rows.iter().any(|r| r.typed.contains(&"ctrl-d".to_string())));
    assert!(rows.iter().any(|r| r.typed == ["escape"]));
    assert!(crate::shortcuts::matches(&rows[0], "preview"));
}

/// What opening costs on the frame: the note read, set and drawn, on a
/// made-up note of 600 blocks. Measuring only:
/// `cargo test --profile quick preview_open_timing -- --ignored --nocapture`
#[gpui::test]
#[ignore]
fn preview_open_timing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-timing");
    let mut md = target_markdown();
    for i in 0..550 {
        md.push_str(&format!("Paragraph {i} with some words in it, a **bold** one and a [[link]] too.\n\n"));
    }
    let big = ws.update(cx, |ws, cx| {
        ws.apply_tool_call("write_note", &json!({ "id_or_slug": notes.target.0.to_string(), "markdown": md }), crate::mcp::Asked::No, cx)
    });
    assert!(big.is_ok());
    cx.run_until_parked();
    let mut times = Vec::new();
    for _ in 0..10 {
        hover(&ws, 0, cx);
        cx.executor().advance_clock(DELAY / 2);
        cx.run_until_parked();
        let t = std::time::Instant::now();
        cx.executor().advance_clock(DELAY);
        cx.run_until_parked();
        times.push(t.elapsed());
        assert!(cx.update(|w, cx| showing(w, cx)));
        cx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
        cx.executor().advance_clock(GRACE * 3);
        cx.run_until_parked();
        assert!(!cx.update(|w, cx| showing(w, cx)));
    }
    println!("each open: {:?}", times.iter().map(|t| format!("{:.1}", t.as_secs_f64() * 1000.)).collect::<Vec<_>>());
    times.sort();
    println!("opening the preview (read, set, drawn), 600 blocks: median {:?}, max {:?}", times[times.len() / 2], times[times.len() - 1]);
}

/// The source note open on one link, `[[target#^blk1]]`, to the block
/// under the far heading; that block's index in the target.
fn block_link_open(ws: &Entity<Workspace>, notes: &Notes, cx: &mut VisualTestContext) -> (usize, BlockId) {
    let (i, id) = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let doc = sh.library.get_mut(notes.target).unwrap();
            let i = doc.blocks.iter().position(|b| b.text.text == "Under the far heading.").expect("the block");
            doc.blocks[i].anchor = Some("blk1".into());
            let id = doc.blocks[i].id;
            crate::persistence::save_changes(&mut sh.library);
            (i, id)
        })
    });
    let slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(notes.target).unwrap().to_string());
    let (src, _) = create(ws, "SYNC TEST preview block source", &format!("To [[{slug}#^blk1]] there.\n"), cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(src, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    (i, id)
}

/// Where the preview is scrolled to, and the blocks it lights.
fn at_and_lit(cx: &mut VisualTestContext) -> (usize, Vec<BlockId>) {
    view(cx).read_with(cx, |ed, _| (ed.list.logical_scroll_top().item_ix, ed.flash.as_ref().map(|f| f.0.clone()).unwrap_or_default()))
}

/// K in Vim's Normal mode on a link to one block: the preview opens at
/// that block, not the note's top, and lights it.
#[gpui::test]
fn vim_k_on_a_block_link_opens_it_at_the_block_lit(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-block-k");
    let (i, id) = block_link_open(&ws, &notes, cx);
    let (block, r) = link(&ws, 0, cx);
    editor(&ws, cx).update_in(cx, |ed, window, cx| {
        ed.set_vim(true, false, cx);
        ed.core.sel = Some(learning_skills_core::editor::Sel::caret(learning_skills_core::editor::Pos { block, offset: r.start + 1 }));
        ed.focus.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("shift-k");
    cx.run_until_parked();
    assert!(panel(cx).is_some(), "K opens it");
    let (top, lit) = at_and_lit(cx);
    assert_ne!(top, 0, "left at the note's top");
    assert_eq!(top, i + 1, "at the block's row");
    assert_eq!(lit, vec![id], "the block lit");
}

/// The same from a hover, after the delay.
#[gpui::test]
fn hovering_a_block_link_opens_it_at_the_block_lit(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-block-hover");
    let (i, id) = block_link_open(&ws, &notes, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some(), "the hover opens it");
    let (top, lit) = at_and_lit(cx);
    assert_eq!(top, i + 1, "at the block's row, not the top");
    assert_eq!(lit, vec![id], "the block lit");
}

/// Build 998's family: a link inside the preview, hovered past the delay
/// and right-clicked, through the window. The preview is an editor too;
/// nothing may update it from inside its own update, and a right-click
/// opens no menu there (it was an AI reply's, and Escape was lost).
#[gpui::test]
fn hovering_and_right_clicking_a_link_inside_the_preview(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-link-inside");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    // The web link in the target's second block, where the preview drew it.
    let v = view(cx);
    let at = v.read_with(cx, |ed, _| {
        let b = ed.core.doc.blocks.iter().find(|b| b.text.spans().any(|(_, m)| m.link.is_some())).expect("a link in the target");
        let r = b.text.spans().find(|(_, m)| m.link.is_some()).unwrap().0.clone();
        let cache = ed.text_cache.borrow();
        let mid = (r.start + r.end) / 2;
        cache.get(&b.id).expect("drawn in the preview").rects_for(mid..mid + 1)[0].center()
    });
    let p = panel(cx).unwrap();
    assert!(p.contains(&at), "the link is inside the card: {at:?} in {p:?}");
    cx.simulate_mouse_move(at, None, Modifiers::none());
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some(), "still open over its own link");
    cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
    // No editor's menu in the card (the preview's own instead), and
    // Escape still closes it: the menu first, then the card.
    assert!(!view(cx).read_with(cx, |ed, _| ed.spell.menu.is_some()), "a menu opened inside the card");
    assert!(cx.debug_bounds("link-preview-menu").is_some(), "not the preview's own menu");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "Escape closes it after a right-click inside");
}

/// The tip under the pointer, as drawn (`None`: no tip).
fn tip(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    editor(ws, cx).read_with(cx, |ed, _| ed.link_tip().map(|(t, _)| t.clone()))
}

/// The owner, on 1016: a note link's black name tip is "no need": the
/// preview shows the note. A web link keeps its address, and a link to a
/// note that isn't there keeps its warning (the preview shows nothing
/// there). The pointing hand stays on all three.
#[gpui::test]
fn a_note_link_has_no_name_tip_but_a_web_or_broken_link_keeps_its_tip(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-no-tip");
    hover(&ws, 0, cx);
    assert!(editor(&ws, cx).read_with(cx, |ed, _| ed.pointing_hand()), "the hand on a note link");
    assert_eq!(tip(&ws, cx), None, "no name tip on a note link, before the preview");
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some(), "the preview instead");
    assert_eq!(tip(&ws, cx), None);
    cx.simulate_mouse_move(gpui::point(gpui::px(1.), gpui::px(1.)), None, Modifiers::none());
    wait(DELAY * 2, cx);
    hover(&ws, 2, cx);
    assert_eq!(tip(&ws, cx).as_deref(), Some("https://example.org"), "a web link keeps its address");
    // A note with a parent: its tip was "Title — in Parent" (his
    // screenshot of 1016). None either.
    let child = ws.update(cx, |ws, cx| ws.apply_tool_call("create_note", &json!({ "title": "SYNC TEST preview child", "markdown": "Under the target.", "parent": notes.target.0.to_string() }), crate::mcp::Asked::No, cx));
    let Ok(crate::mcp::Outcome::Done(parts)) = child else { panic!("create_note under the target") };
    let v: serde_json::Value = serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap();
    let child_slug = v["slug"].as_str().unwrap().to_string();
    let (to_child, _) = create(&ws, "SYNC TEST link to a child", &format!("See [[{child_slug}]] here.\n"), cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(to_child, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    hover(&ws, 0, cx);
    assert!(editor(&ws, cx).read_with(cx, |ed, _| ed.link_hover.as_ref().is_some_and(|(l, _)| l.contains(" \u{2014} in "))), "it is a note with a parent");
    assert_eq!(tip(&ws, cx), None, "no \"Title — in Parent\" tip either");
    cx.simulate_mouse_move(gpui::point(gpui::px(1.), gpui::px(1.)), None, Modifiers::none());
    wait(DELAY * 2, cx);
    let (broken, _) = create(&ws, "SYNC TEST broken link", "See [[no-such-note-anywhere]] here.\n", cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(broken, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    hover(&ws, 0, cx);
    let t = tip(&ws, cx).expect("a broken link keeps its tip");
    assert!(t.starts_with("No note"), "the warning, not a name: {t}");
}

// ---- The owner on 1019: a click anywhere opens it; a right-click is its own menu ----

/// A point in the preview's text, away from its title and its scroll bar.
fn body(cx: &mut VisualTestContext) -> Point<Pixels> {
    let p = panel(cx).expect("open");
    let at = point(p.left() + px(60.), p.bottom() - px(40.));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    at
}

fn right_click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
}

fn tab_count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.read_with(cx, |ws, _| ws.tabs.len())
}

/// The title, where a click opens the note (as in 1029).
fn title(cx: &mut VisualTestContext) -> Point<Pixels> {
    let at = cx.debug_bounds("link-preview-title").expect("the title").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    at
}

/// As in 1029 (the owner, on 1094: "bring back the previous one"): a
/// click in its body opens nothing and closes nothing, and places no
/// caret or selection; the body only scrolls.
#[gpui::test]
fn a_click_in_its_body_opens_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-click-body");
    let tabs = tab_count(&ws, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = body(cx);
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_some(), "it stays open");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source), "nothing opened");
    assert!(view(cx).read_with(cx, |ed, _| ed.core.sel.is_none()), "no caret or selection in the preview");
    cx.simulate_click(at, Modifiers::command());
    cx.run_until_parked();
    assert_eq!(tab_count(&ws, cx), tabs, "a ⌘-click in the body opens no tab");
}

/// A click on its title opens its note and closes it, as in 1029; ⌘ opens
/// it in a new tab.
#[gpui::test]
fn a_click_on_its_title_opens_its_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-click-title");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = title(cx);
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_none());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.target));
}

#[gpui::test]
fn a_cmd_click_on_its_title_opens_its_note_in_a_new_tab(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-cmd-click");
    let tabs = tab_count(&ws, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = title(cx);
    cx.simulate_click(at, Modifiers::command());
    cx.run_until_parked();
    assert!(panel(cx).is_none());
    assert_eq!(tab_count(&ws, cx), tabs + 1, "no new tab");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source), "the note behind changed");
}

/// A link in the preview's text opens nothing, as in 1029: not its own
/// target, not the preview's note.
#[gpui::test]
fn a_link_inside_it_opens_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-inner-link");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let v = view(cx);
    let at = v.read_with(cx, |ed, _| {
        let b = ed.core.doc.blocks.iter().find(|b| b.text.spans().any(|(_, m)| m.link.is_some())).expect("a link in the target");
        let r = b.text.spans().find(|(_, m)| m.link.is_some()).unwrap().0.clone();
        let mid = (r.start + r.end) / 2;
        ed.text_cache.borrow().get(&b.id).expect("drawn").rects_for(mid..mid + 1)[0].center()
    });
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_some());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source));
}

/// Scrolling it is scrolling, never a click.
#[gpui::test]
fn scrolling_it_opens_nothing(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-scroll-no-click");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = body(cx);
    for _ in 0..3 {
        scroll_at(at, cx);
    }
    assert!(panel(cx).is_some());
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source));
}

/// A right-click: the preview's own menu, over it, and no menu of the
/// note behind or of the preview's editor. Esc closes the menu, then a
/// second Esc the preview.
#[gpui::test]
fn a_right_click_opens_its_own_menu_above_it(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _) = open(cx, "preview-right-click");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = body(cx);
    right_click(at, cx);
    let menu = cx.debug_bounds("link-preview-menu").expect("its own menu");
    assert!(panel(cx).is_some(), "the preview closed");
    for item in ["preview-menu-open", "preview-menu-open-tab", "preview-menu-open-right", "preview-menu-copy"] {
        assert!(cx.debug_bounds(item).is_some(), "no {item}");
    }
    assert!(!editor(&ws, cx).read_with(cx, |ed, _| ed.spell.menu.is_some()), "the note's own menu opened");
    assert!(!view(cx).read_with(cx, |ed, _| ed.spell.menu.is_some()), "the preview's editor's menu opened");
    // Over the card: the item at the press is the menu's.
    assert!(menu.contains(&(at + point(px(8.), px(8.)))), "the menu isn't where the press was: {menu:?} at {at:?}");
    // The pointer resting on the menu, outside the card, keeps both.
    cx.simulate_mouse_move(menu.center(), None, Modifiers::none());
    wait(GRACE * 3, cx);
    assert!(panel(cx).is_some() && cx.debug_bounds("link-preview-menu").is_some(), "closed while the menu was in use");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("link-preview-menu").is_none(), "Esc didn't close the menu");
    assert!(panel(cx).is_some(), "the first Esc closed the preview too");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "the second Esc didn't close the preview");
}

#[gpui::test]
fn its_menu_opens_the_note_in_a_new_tab(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-menu-tab");
    let tabs = tab_count(&ws, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = body(cx);
    right_click(at, cx);
    let item = cx.debug_bounds("preview-menu-open-tab").expect("the item");
    cx.simulate_mouse_move(item.center(), None, Modifiers::none());
    cx.simulate_click(item.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_none() && cx.debug_bounds("link-preview-menu").is_none());
    assert_eq!(tab_count(&ws, cx), tabs + 1);
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source));
}

#[gpui::test]
fn its_menu_copies_a_link_to_the_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-menu-copy");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = body(cx);
    right_click(at, cx);
    let item = cx.debug_bounds("preview-menu-copy").expect("the item");
    cx.simulate_mouse_move(item.center(), None, Modifiers::none());
    cx.simulate_click(item.center(), Modifiers::none());
    cx.run_until_parked();
    let want = ws.read_with(cx, |ws, cx| learning_skills_core::links::note_link(ws.lib(cx), notes.target)).expect("a link");
    let got = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(got.as_deref(), Some(want.as_str()));
    assert!(cx.debug_bounds("link-preview-menu").is_none(), "the menu stayed");
}

/// A second preview, of another note, opens that note from its title too.
#[gpui::test]
fn a_click_on_a_second_preview_opens_its_own_note(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-click-second");
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = title(cx);
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.target));
    // A note linking to the source: its preview, then a click.
    let src_slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(notes.source).unwrap().to_string());
    let (third, _) = create(&ws, "SYNC TEST preview third", &format!("Back to [[{src_slug}]] now.\n"), cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(third, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    let at = title(cx);
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert!(panel(cx).is_none(), "the second preview stayed open");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(notes.source), "the second click opened nothing");
}

/// A right-click on a link shows its menu and not the preview: an open
/// preview closes, and one waiting for its delay doesn't come (the owner,
/// on 1094: both showed together).
#[gpui::test]
fn a_right_click_on_a_link_shows_the_menu_not_the_preview(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, _notes) = open(cx, "preview-right-click");
    let menu_open = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| editor(ws, cx).read_with(cx, |ed, _| ed.spell.menu.is_some());
    // Open first, then the right-click.
    let at = hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some(), "the preview is open");
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert!(menu_open(&ws, cx), "the menu");
    assert!(panel(cx).is_none(), "and no preview");
    wait(DELAY * 3, cx);
    assert!(panel(cx).is_none(), "still none with the pointer on the link");
    // Right-clicked before the delay: the preview never comes.
    editor(&ws, cx).update(cx, |ed, cx| ed.close_menu(cx));
    cx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
    wait(DELAY * 3, cx);
    let at = hover(&ws, 1, cx);
    wait(DELAY / 3, cx);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    wait(DELAY * 3, cx);
    assert!(menu_open(&ws, cx));
    assert!(panel(cx).is_none(), "the waiting preview didn't come");
}

/// A note of 16 paragraphs with large made-up pictures (`png`, `svg` or
/// both), each a different height, and a note linking to it, open.
fn picture_notes<'a>(cx: &'a mut TestAppContext, kind: &str, name: &str) -> (Entity<Workspace>, &'a mut VisualTestContext, crate::persistence::TestDir, Vec<std::path::PathBuf>) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    let assets = crate::persistence::assets_dir();
    std::fs::create_dir_all(&assets).unwrap();
    let (mut md, mut files) = (String::from("# Pictures\n\n"), Vec::new());
    for i in 0..16usize {
        md.push_str(&format!("Paragraph {i}. {}\n\n", "Some made-up words to wrap. ".repeat(i % 5 * 3 + 1)));
        let png = kind == "png" || (kind == "mixed" && i % 3 == 1);
        let svg = kind == "svg" || (kind == "mixed" && i % 3 == 2);
        if png {
            let img = ::image::RgbaImage::from_fn(1600, 900 + (i as u32 % 3) * 300, |x, y| ::image::Rgba([(x % 255) as u8, (y % 255) as u8, (i * 17 % 255) as u8, 255]));
            let f = assets.join(format!("late{i}.png"));
            img.save(&f).unwrap();
            md.push_str(&format!("![](late{i}.png)\n\n"));
            files.push(f);
        }
        if svg {
            let f = assets.join(format!("late{i}.svg"));
            std::fs::write(&f, format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 {}"><rect x="4" y="4" width="300" height="200" fill="none" stroke="black"/></svg>"#, 200 + i * 40)).unwrap();
            md.push_str(&format!("![](late{i}.svg)\n\n"));
            files.push(f);
        }
    }
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let (_, slug) = create(&ws, "SYNC TEST pictures", &md, cx);
    let (source, _) = create(&ws, "SYNC TEST links to pictures", &format!("See [[{slug}]] first.\n"), cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(source, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    (ws, cx, dir, files)
}

/// Reading a picture's size and decoding it take this long (a slow disk,
/// large files), and a frame reads none itself; `None` puts it back.
fn slow_pictures(reads_ms: Option<u64>, decodes_ms: Option<u64>) {
    use crate::editor::image::{BUDGET, SLOW_DECODES, SLOW_READS};
    BUDGET.set(reads_ms.map(|_| Duration::ZERO));
    SLOW_READS.set(reads_ms.map(Duration::from_millis));
    SLOW_DECODES.set(decodes_ms.map(Duration::from_millis));
}

/// How many of `files` have a known size.
fn sizes_known(files: &[std::path::PathBuf]) -> usize {
    files.iter().filter(|f| crate::editor::image::known(f).is_some()).count()
}

/// His recorded glide over the open preview, at 120 Hz: the frames where
/// rows on screen moved against each other (a row's height corrected in
/// view), by more than 0.75 pt, and the largest such move; and how often
/// the pacer took the list for moved by something else and let the glide
/// go unpaced.
fn glide_over_preview(cx: &mut VisualTestContext) -> (usize, f32, usize) {
    let at = panel(cx).expect("the preview is drawn").center();
    let v = view(cx);
    glide_over(&v, at, cx)
}

/// The same over `v`, with the pointer at `at`.
fn glide_over(v: &Entity<Editor>, at: Point<Pixels>, cx: &mut VisualTestContext) -> (usize, f32, usize) {
    use crate::design::pace::{TEST_PHASES, glide::GLIDE};
    let snap = |cx: &mut VisualTestContext| {
        v.read_with(cx, |ed, _| {
            let vp = ed.list.viewport_bounds();
            let near = |y: Pixels| y >= vp.origin.y - px(400.) && y <= vp.bottom() + px(400.);
            ed.text_cache.borrow().iter().filter(|(_, l)| near(l.bounds.origin.y)).map(|(b, l)| (b.0, f32::from(l.bounds.origin.y))).collect::<std::collections::HashMap<u64, f32>>()
        })
    };
    let (mut elapsed, mut next, mut ms) = (0f32, 0usize, 0f32);
    let mut last = snap(cx);
    let (mut shifts, mut worst) = (0usize, 0f32);
    while ms <= GLIDE.last().unwrap().0 + 400. {
        while next < GLIDE.len() && GLIDE[next].0 <= ms {
            let (t, dy, ph, mo) = GLIDE[next];
            if t > elapsed {
                cx.executor().advance_clock(Duration::from_secs_f32((t - elapsed) / 1000.));
                elapsed = t;
            }
            TEST_PHASES.set(Some((ph as usize, mo as usize)));
            let touch_phase = if ph == 8 { gpui::TouchPhase::Ended } else { gpui::TouchPhase::Moved };
            cx.simulate_event(gpui::ScrollEvent { position: at, delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))), modifiers: Modifiers::none(), touch_phase, ..Default::default() });
            TEST_PHASES.set(None);
            next += 1;
        }
        if ms > elapsed {
            cx.executor().advance_clock(Duration::from_secs_f32((ms - elapsed) / 1000.));
            elapsed = ms;
        }
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let now = snap(cx);
        let moved: Vec<f32> = now.iter().filter_map(|(id, y)| last.get(id).map(|y0| y - y0)).collect();
        let off = moved.iter().copied().fold(f32::MIN, f32::max) - moved.iter().copied().fold(f32::MAX, f32::min);
        if off > 0.75 {
            shifts += 1;
        }
        worst = worst.max(off.max(0.));
        last = now;
        ms += 1000. / 120.;
    }
    (shifts, worst, v.read_with(cx, |ed, _| ed.pacer.borrow().trace().3 as usize))
}

/// The pictures' sizes are read while the pointer rests on the link, so
/// the preview opens with every row at its real height.
#[gpui::test]
fn a_preview_opens_with_its_pictures_sizes_known(cx: &mut TestAppContext) {
    let (ws, cx, _dir, files) = picture_notes(cx, "mixed", "preview-sizes-known");
    slow_pictures(Some(200), Some(300));
    assert_eq!(sizes_known(&files), 0, "nothing read before the pointer rests on the link");
    hover(&ws, 0, cx);
    wait(DELAY + Duration::from_millis(5), cx);
    assert!(panel(cx).is_some(), "it opens after the delay");
    assert_eq!(sizes_known(&files), files.len(), "every size is known when it opens");
    slow_pictures(None, None);
}

/// A size that takes longer than the delay doesn't hold the preview: it
/// opens on time, and the size comes in as before.
#[gpui::test]
fn a_slow_size_doesn_t_hold_the_preview(cx: &mut TestAppContext) {
    let (ws, cx, _dir, files) = picture_notes(cx, "png", "preview-sizes-slow");
    slow_pictures(Some(DELAY.as_millis() as u64 * 2), None);
    hover(&ws, 0, cx);
    wait(DELAY + Duration::from_millis(5), cx);
    assert!(panel(cx).is_some(), "it opens after the delay, sizes or not");
    assert!(sizes_known(&files) < files.len(), "this disk is slower than the delay");
    // One size a batch on this disk: 16 of them at 800 ms.
    wait(Duration::from_secs(20), cx);
    assert_eq!(sizes_known(&files), files.len(), "and the sizes come in afterwards");
    slow_pictures(None, None);
}

/// His glide over a fresh preview whose pictures' sizes come slowly
/// (200 ms) and decode slowly (300 ms), and a frame reads none itself: no
/// row on screen moves against the others, and the glide is paced to its
/// end. Before the fix, sizes came mid-glide: rows in view grew or shrank
/// by 20 to 55 pt, and the pacer let the rest of the glide go unpaced.
/// Each kind in a test of its own: the size reader's state is the
/// thread's.
fn glide_over_fresh_preview(kind: &str, cx: &mut TestAppContext) {
    let (ws, cx, _dir, _) = picture_notes(cx, kind, &format!("preview-sizes-glide-{kind}"));
    crate::design::pace::set_on(true);
    slow_pictures(Some(200), Some(300));
    hover(&ws, 0, cx);
    wait(DELAY + Duration::from_millis(5), cx);
    let (shifts, worst, stops) = glide_over_preview(cx);
    slow_pictures(None, None);
    assert_eq!((shifts, stops), (0, 0), "{kind}: frames where rows in view moved (worst {worst:.1} pt), and the pacer's stops");
}

#[gpui::test]
fn a_glide_over_a_fresh_preview_of_photos_doesn_t_jump_when_sizes_are_slow(cx: &mut TestAppContext) {
    glide_over_fresh_preview("png", cx);
}

#[gpui::test]
fn a_glide_over_a_fresh_preview_of_drawings_doesn_t_jump_when_sizes_are_slow(cx: &mut TestAppContext) {
    glide_over_fresh_preview("svg", cx);
}

#[gpui::test]
fn a_glide_over_a_fresh_mixed_preview_doesn_t_jump_when_sizes_are_slow(cx: &mut TestAppContext) {
    glide_over_fresh_preview("mixed", cx);
}


/// His glide over a note itself whose drawings' sizes come late (600 ms;
/// a frame reads sizes for its usual 8 ms): rows above the place being
/// read get their real heights mid-glide, and the glide is still paced to
/// its end. Before, the pacer took the list's top moving for an outside
/// move and let the rest go unpaced. (A drawing in view that gets its
/// height still pushes what's under it: that isn't counted here.)
#[gpui::test]
fn a_glide_over_a_note_whose_drawings_come_late_is_paced_to_its_end(cx: &mut TestAppContext) {
    let (ws, cx, _dir, files) = picture_notes(cx, "svg", "note-sizes-late");
    crate::design::pace::set_on(true);
    let id = ws.read_with(cx, |ws, cx| {
        let l = ws.lib(cx);
        l.roots().iter().copied().find(|id| l.get(*id).is_some_and(|d| d.title.text == "SYNC TEST pictures"))
    });
    crate::editor::image::SLOW_READS.set(Some(Duration::from_millis(600)));
    crate::editor::image::SLOW_DECODES.set(Some(Duration::from_millis(600)));
    ws.update_in(cx, |ws, window, cx| ws.open(id.unwrap(), window, cx));
    cx.run_until_parked();
    let ed = editor(&ws, cx);
    let at = ed.read_with(cx, |ed, _| ed.list.viewport_bounds().center());
    assert!(sizes_known(&files) < files.len(), "some sizes come during the glide");
    let (_, _, stops) = glide_over(&ed, at, cx);
    slow_pictures(None, None);
    assert_eq!(stops, 0, "the glide is paced to its end");
}

/// A preview over a note whose own drawings above the link get their
/// sizes while the preview is glided: the note behind doesn't move.
#[gpui::test]
fn a_glide_over_the_preview_never_moves_the_note_behind_when_its_sizes_come(cx: &mut TestAppContext) {
    let (ws, cx, _dir, _) = picture_notes(cx, "png", "behind-sizes-late");
    crate::design::pace::set_on(true);
    let assets = crate::persistence::assets_dir();
    let mut md = String::new();
    for i in 0..4 {
        std::fs::write(assets.join(format!("above{i}.svg")), format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 {}"><rect width="40" height="40"/></svg>"#, 60 + i * 30)).unwrap();
        md.push_str(&format!("![](above{i}.svg)\n\n"));
    }
    let target = ws.read_with(cx, |ws, cx| {
        let l = ws.lib(cx);
        l.roots().iter().copied().find(|id| l.get(*id).is_some_and(|d| d.title.text == "SYNC TEST pictures")).and_then(|id| l.slug(id).map(str::to_string))
    });
    md.push_str(&format!("See [[{}]] here.\n\nAfter.\n", target.unwrap()));
    crate::editor::image::SLOW_READS.set(Some(Duration::from_millis(600)));
    crate::editor::image::SLOW_DECODES.set(Some(Duration::from_millis(600)));
    let (note, _) = create(&ws, "SYNC TEST drawings above a link", &md, cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(note, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    let ed = editor(&ws, cx);
    // The link's paragraph at the top of the view.
    ed.update(cx, |ed, cx| {
        ed.list.scroll_to(gpui::ListOffset { item_ix: 5, offset_in_item: px(0.) });
        cx.notify();
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    hover(&ws, 0, cx);
    wait(DELAY + Duration::from_millis(5), cx);
    let place = |cx: &mut VisualTestContext| ed.read_with(cx, |ed, _| ed.list.logical_scroll_top());
    let before = place(cx);
    glide_over_preview(cx);
    slow_pictures(None, None);
    assert!(panel(cx).is_some(), "the preview stayed open");
    assert_eq!(place(cx), before, "the note behind is where it was");
}

/// A picture inside another block (a list item's child) is read ahead too.
#[test]
fn pictures_under_other_blocks_are_read_ahead() {
    use learning_skills_core::{Block, BlockId, BlockKind};
    let pic = |s: &str| Block::new(BlockId(2), BlockKind::Image { src: s.into(), alt: None, width: None });
    let mut item = Block::new(BlockId(1), BlockKind::Bullet);
    item.children.push(pic("inner.png"));
    assert_eq!(crate::editor::picture_sizes::pictures(&[pic("top.png"), item]), ["top.png", "inner.png"]);
}

// ---- A moved or missing block (`block-links-left.md`, 3 and the
// reviewer's 3). Nothing is rewritten; the lookup is his own UI only.

/// A note "SYNC TEST preview elsewhere" whose block "The moved block."
/// carries `anchor`, and the source note open on one link,
/// `[[target#^anchor]]`, to the target, which doesn't hold it. That
/// note and its block.
fn moved_link_open(ws: &Entity<Workspace>, notes: &Notes, anchor: Option<&str>, cx: &mut VisualTestContext) -> (DocId, BlockId) {
    let before: String = (0..40).map(|i| format!("Before it {i}.\n\n")).collect();
    let (other, _) = create(ws, "SYNC TEST preview elsewhere", &format!("{before}The moved block.\n\n{before}"), cx);
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |sh, _| {
            let doc = sh.library.get_mut(other).unwrap();
            let b = doc.blocks.iter_mut().find(|b| b.text.text == "The moved block.").expect("the block");
            b.anchor = anchor.map(str::to_string);
            let id = b.id;
            crate::persistence::save_changes(&mut sh.library);
            id
        })
    });
    let slug = ws.read_with(cx, |ws, cx| ws.lib(cx).slug(notes.target).unwrap().to_string());
    let (src, _) = create(ws, "SYNC TEST preview moved source", &format!("To [[{slug}#^mv12ab]] there.\n"), cx);
    ws.update_in(cx, |ws, window, cx| {
        ws.open(src, window, cx);
        ws.refocus_editor(window, cx);
    });
    cx.run_until_parked();
    (other, id)
}

/// The shown note's title and the line under it, if any.
fn shown_title_and_line(cx: &mut VisualTestContext) -> Option<(String, Option<&'static str>)> {
    cx.update(|window, cx| match state(window, cx).open.as_ref().map(|o| &o.what) {
        Some(What::Note { title, line, .. }) => Some((title.clone(), *line)),
        _ => None,
    })
}

/// A moved block's preview is the note it moved to, at the block, lit,
/// with no line: that's where following it goes.
#[gpui::test]
fn a_moved_blocks_preview_shows_where_it_went(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-moved");
    let (other, id) = moved_link_open(&ws, &notes, Some("mv12ab"), cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some(), "the hover opens it");
    assert_eq!(shown_title_and_line(cx), Some(("SYNC TEST preview elsewhere".into(), None)));
    assert_eq!(view(cx).read_with(cx, |ed, _| ed.core.doc.blocks.clone()), blocks_of(&ws, other, cx), "the note it moved to");
    let (top, lit) = at_and_lit(cx);
    assert_eq!(top, 41, "at the block's row");
    assert_eq!(lit, vec![id], "the block lit");
}

/// A block in no note: the named note, at its top, with the line under
/// its title.
#[gpui::test]
fn a_missing_blocks_preview_says_so(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-missing");
    moved_link_open(&ws, &notes, None, cx);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    assert_eq!(shown_title_and_line(cx), Some(("SYNC TEST preview target".into(), Some("That block isn't in this note any more"))));
    assert_eq!(view(cx).read_with(cx, |ed, _| ed.core.doc.blocks.clone()), blocks_of(&ws, notes.target, cx));
    assert_eq!(at_and_lit(cx), (0, vec![]), "the top, nothing lit");
    assert!(cx.debug_bounds("link-preview-missing").is_some(), "the line is drawn");
}

/// The lookup runs once for a hover, not per frame, and not again for
/// the same link while the library is unchanged.
#[gpui::test]
fn the_moved_block_lookup_runs_once(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    let (ws, cx, _dir, notes) = open(cx, "preview-moved-once");
    moved_link_open(&ws, &notes, Some("mv12ab"), cx);
    crate::editor::wikilink::SCANS.set(0);
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    for _ in 0..30 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    assert!(panel(cx).is_some());
    assert_eq!(crate::editor::wikilink::SCANS.get(), 1, "one scan for the hover, none per frame");
    // Off the link and the card, closed, then on it again.
    cx.simulate_mouse_move(point(px(5.), px(5.)), None, Modifiers::none());
    wait(GRACE * 3, cx);
    assert!(panel(cx).is_none());
    hover(&ws, 0, cx);
    wait(DELAY * 2, cx);
    assert!(panel(cx).is_some());
    assert_eq!(crate::editor::wikilink::SCANS.get(), 1, "the same link, the library unchanged: no new scan");
}
