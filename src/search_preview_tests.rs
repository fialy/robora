//! The ⌘K preview, drawn by a read-only editor, in a whole `Workspace` on
//! a temporary library (search-preview.md).

use super::{PREVIEW_SET, PREVIEW_WAIT};
use crate::app::Workspace;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, size, px};
use learning_skills_core::DocId;
use learning_skills_core::format::markdown::from_markdown;
use std::time::Duration;

fn guard(name: &str) -> impl Sized {
    // The look first, and let go last: the folder goes while it's held.
    let look = crate::design::theme_tests::hold_look();
    (crate::persistence::TestDir::new(&format!("preview-{name}")), look)
}

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new_in(window, cx));
    cx.simulate_resize(size(px(1300.), px(900.)));
    cx.run_until_parked();
    (ws, cx)
}

fn note(ws: &Entity<Workspace>, title: &str, body: &str, cx: &mut VisualTestContext) -> DocId {
    let id = ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.create_note(title, None).unwrap()));
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| s.library.get_mut(id).unwrap().blocks = from_markdown(body)));
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| crate::persistence::save_changes(&mut s.library)));
    id
}

/// ⌘K open, `q` typed, and the wait over.
fn search(ws: &Entity<Workspace>, q: &str, cx: &mut VisualTestContext) {
    ws.update_in(cx, |ws, window, cx| crate::search_overlay::open_search(ws, window, cx));
    cx.run_until_parked();
    let keys: Vec<String> = q.chars().map(|c| if c == ' ' { "space".into() } else { c.to_string() }).collect();
    cx.simulate_keystrokes(&keys.join(" "));
    rest(cx);
}

fn rest(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(PREVIEW_WAIT + Duration::from_millis(20));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, _| ws.search.shown)
}

fn preview_blocks(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<learning_skills_core::Block> {
    ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).core.doc.blocks.clone())
}

/// Row `i` of the preview (its blocks are 1..): drawn inside the pane.
fn drawn(i: usize, cx: &mut VisualTestContext) -> bool {
    let pane = cx.debug_bounds("search-preview").expect("the preview");
    let name: &'static str = Box::leak(format!("preview-row-{i}").into_boxed_str());
    cx.debug_bounds(name).is_some_and(|r| r.bottom() > pane.top() && r.top() < pane.bottom())
}

const BODY: &str = "Intro with a **bold** word.\n\n- top item\n    - nested child\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n```\nlet code = 1;\n```";

/// 1. Nested items, a table, a code block and bold, as the editor draws
/// them: every block is a row of the preview, the table as its cells.
#[gpui::test]
fn a_note_previews_as_the_editor_draws_it(cx: &mut TestAppContext) {
    let _g = guard("drawn");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST preview", BODY, cx);
    search(&ws, "intro", cx);
    assert_eq!(shown(&ws, cx), Some(id));
    let blocks = preview_blocks(&ws, cx);
    let lib = ws.read_with(cx, |ws, cx| ws.shared.read(cx).library.get(id).unwrap().blocks.clone());
    assert_eq!(blocks, lib, "the library's blocks, as saved");
    assert!(blocks.iter().any(|b| b.text.text == "nested child"), "{blocks:?}");
    for i in 1..=blocks.len() {
        assert!(drawn(i, cx), "row {i} of {} is drawn", blocks.len());
    }
    let table = blocks.iter().find_map(|b| match &b.kind {
        learning_skills_core::BlockKind::Table(t) => Some(t.clone()),
        _ => None,
    });
    let cell = table.expect("a table").rows[1][1].id;
    assert!(ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).laid_out(cell)), "the table's cells are laid out each");
    let bold = blocks[0].id;
    assert!(ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).laid_out(bold)));
}

/// 2. The preview scrolls to the matched word and marks it.
#[gpui::test]
fn the_preview_scrolls_to_the_match_and_marks_it(cx: &mut TestAppContext) {
    let _g = guard("match");
    let (ws, cx) = open(cx);
    let mut body: Vec<String> = (0..120).map(|i| format!("Filler line {i}.")).collect();
    body.push("Here is the zebracorn.".into());
    note(&ws, "SYNC TEST long", &body.join("\n\n"), cx);
    search(&ws, "zebracorn", cx);
    let blocks = preview_blocks(&ws, cx);
    let at = blocks.iter().position(|b| b.text.text.contains("zebracorn")).unwrap();
    assert!(drawn(at + 1, cx), "the match's row is in view");
    assert!(!drawn(1, cx), "the top isn't");
    let marks = ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).marks().clone());
    assert_eq!(marks.get(&blocks[at].id), Some(&vec![12..21]));
    assert_eq!(marks.len(), 1, "only where it's found");
    let painted = ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).painted_marks());
    assert_eq!(painted.get(&blocks[at].id), Some(&vec![12..21]), "painted as Vim's matches are");
}

/// A match in a table's cell is marked and painted there, as in a block.
#[gpui::test]
fn a_match_in_a_cell_is_marked_and_painted(cx: &mut TestAppContext) {
    let _g = guard("cell");
    let (ws, cx) = open(cx);
    // Found by the paragraph (the search's index doesn't read cells).
    note(&ws, "SYNC TEST cell", "Above the zebracorn table.\n\n| name | kind |\n| --- | --- |\n| the zebracorn | rare |", cx);
    crate::editor::text::PAINTED_HITS.with_borrow_mut(|p| p.clear());
    search(&ws, "zebracorn", cx);
    let blocks = preview_blocks(&ws, cx);
    let cell = blocks.iter().find_map(|b| match &b.kind {
        learning_skills_core::BlockKind::Table(t) => Some(t.rows[1][0].id),
        _ => None,
    });
    let cell = cell.expect("a table");
    let marks = ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).marks().clone());
    assert_eq!(marks.get(&cell), Some(&vec![4..13]), "{marks:?}");
    let painted = crate::editor::text::PAINTED_HITS.with_borrow(|p| p.get(&cell).cloned());
    assert_eq!(painted, Some(vec![4..13]), "painted in the cell");
}

/// 3. Ten quick moves, 30 ms apart: the preview follows them, at most
/// once per `PREVIEW_WAIT`, and ends on the last one.
#[gpui::test]
fn quick_moves_set_the_preview_at_most_once_per_wait(cx: &mut TestAppContext) {
    let _g = guard("moves");
    let (ws, cx) = open(cx);
    for i in 0..12 {
        note(&ws, &format!("SYNC TEST step {i:02}"), "steps body", cx);
    }
    search(&ws, "steps", cx);
    let first = PREVIEW_SET.get();
    for _ in 0..10 {
        cx.simulate_keystrokes("down");
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
    }
    rest(cx);
    // 300 ms of moves: the first at once, then one per 80 ms, and the last.
    let sets = PREVIEW_SET.get() - first;
    assert!((3..=6).contains(&sets), "set {sets} times while moving");
    let want = ws.read_with(cx, |ws, _| ws.search.results[ws.search.cursor].id);
    assert_eq!(ws.read_with(cx, |ws, _| ws.search.cursor), 10);
    assert_eq!(shown(&ws, cx), Some(want));
}

/// One step after a rest shows its note at once, in the next frame: no
/// wait for a burst that isn't coming. Holding the key (moves closer
/// than `PREVIEW_WAIT`) still waits for the burst to end.
#[gpui::test]
fn a_single_step_shows_at_once(cx: &mut TestAppContext) {
    let _g = guard("single-step");
    let (ws, cx) = open(cx);
    for i in 0..4 {
        note(&ws, &format!("SYNC TEST single {i:02}"), "single body", cx);
    }
    search(&ws, "single", cx);
    for _ in 0..2 {
        cx.executor().advance_clock(PREVIEW_WAIT * 2);
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        let want = ws.read_with(cx, |ws, _| ws.search.results[ws.search.cursor].id);
        assert_eq!(shown(&ws, cx), Some(want), "shown without waiting");
    }
    // A burst: the second move, right after the first, waits.
    cx.executor().advance_clock(PREVIEW_WAIT * 2);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let first = shown(&ws, cx);
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), first, "held back while moving fast");
    rest(cx);
    let want = ws.read_with(cx, |ws, _| ws.search.results[ws.search.cursor].id);
    assert_eq!(shown(&ws, cx), Some(want), "and shown once it rests");
}

/// A burst of five moves 20 ms apart (a held key): the first shows at
/// once, the preview follows during the burst (not blank until it ends),
/// and the last always shows.
#[gpui::test]
fn a_burst_of_moves_shows_the_first_at_once_one_between_and_the_last(cx: &mut TestAppContext) {
    let _g = guard("burst");
    let (ws, cx) = open(cx);
    for i in 0..8 {
        note(&ws, &format!("SYNC TEST burst {i:02}"), "burst body", cx);
    }
    search(&ws, "burst", cx);
    cx.executor().advance_clock(PREVIEW_WAIT * 2);
    let selected = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.search.results[ws.search.cursor].id);
    let mut seen = Vec::new();
    for i in 0..5 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        if i == 0 {
            assert_eq!(shown(&ws, cx), Some(selected(&ws, cx)), "the first move: at once");
        }
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        seen.push(shown(&ws, cx));
    }
    let (first, last) = (seen[0], selected(&ws, cx));
    assert!(seen.iter().any(|s| *s != first && *s != Some(last)), "one shown between the first and the last: {seen:?}");
    rest(cx);
    assert_eq!(shown(&ws, cx), Some(last), "the last always shows");
    // Closed and opened again at once: a fresh start, the first move
    // shown at once (no wait left over from the burst).
    ws.update_in(cx, crate::search_overlay::close_search);
    ws.update_in(cx, crate::search_overlay::open_search);
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(shown(&ws, cx), Some(selected(&ws, cx)), "after opening again: at once");
}

/// A key typed after a rest shows its first result in its own frame,
/// as a move does; the field doesn't make him wait.
#[gpui::test]
fn a_key_typed_after_a_rest_shows_at_once(cx: &mut TestAppContext) {
    let _g = guard("typed");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST apple pie", "fruit", cx);
    let apricot = note(&ws, "SYNC TEST apricot jam", "fruit", cx);
    search(&ws, "ap", cx);
    cx.executor().advance_clock(PREVIEW_WAIT * 2);
    cx.simulate_keystrokes("r");
    cx.run_until_parked();
    assert_eq!(ws.read_with(cx, |ws, _| ws.search.results.iter().map(|r| r.id).collect::<Vec<_>>()), vec![apricot]);
    assert_eq!(shown(&ws, cx), Some(apricot), "shown in the key's own frame");
}

/// 4. Previewing changes nothing: no modified time, no visit, nothing
/// recent, nothing to sync, the open note's editor untouched.
#[gpui::test]
fn previewing_saves_and_records_nothing(cx: &mut TestAppContext) {
    let _g = guard("nothing");
    crate::persistence::with_conn(|c| learning_skills_store::log::enable_sync(c, None).unwrap());
    let (ws, cx) = open(cx);
    let open_one = note(&ws, "SYNC TEST open", "the open body", cx);
    let other = note(&ws, "SYNC TEST other", "the other body", cx);
    ws.update_in(cx, |ws, window, cx| ws.open(open_one, window, cx));
    cx.run_until_parked();
    let pending = || {
        let mut n = 0;
        crate::persistence::with_conn(|c| n = learning_skills_store::log::pending(c).unwrap().len());
        n
    };
    let before = (pending(), ws.read_with(cx, |ws, cx| ws.shared.read(cx).library.get(other).unwrap().modified_at), ws.read_with(cx, |ws, _| ws.search.recent.ids()));
    let doc = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.clone());
    search(&ws, "other", cx);
    assert_eq!(shown(&ws, cx), Some(other));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    ws.update(cx, |ws, cx| ws.shared.update(cx, |s, _| crate::persistence::save_changes(&mut s.library)));
    let after = (pending(), ws.read_with(cx, |ws, cx| ws.shared.read(cx).library.get(other).unwrap().modified_at), ws.read_with(cx, |ws, _| ws.search.recent.ids()));
    assert_eq!(before, after);
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(open_one));
    assert_eq!(ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.clone()), doc);
    assert!(preview_blocks(&ws, cx).is_empty(), "closed: the preview is let go");
}

/// 5. With web pictures off, a web picture in the preview isn't asked
/// for; on, it is.
#[gpui::test]
fn web_pictures_follow_the_setting(cx: &mut TestAppContext) {
    let _g = guard("web");
    let (base, asked) = crate::reply_pictures::tests::server();
    let (ws, cx) = open(cx);
    crate::editor::image::set_web_pictures(false);
    note(&ws, "SYNC TEST pic", &format!("Pictured here.\n\n![]({base}/off.png)"), cx);
    search(&ws, "pictured", cx);
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "off: never asked for");
    crate::editor::image::set_web_pictures(true);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    note(&ws, "SYNC TEST pic on", &format!("Shown here.\n\n![]({base}/on.png)"), cx);
    search(&ws, "shown", cx);
    for _ in 0..100 {
        if asked.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    assert!(asked.load(std::sync::atomic::Ordering::SeqCst) > 0, "on: the preview draws it, as a note does");
}

/// 6. A locked note previews like any note (locks are about the AI).
#[gpui::test]
fn a_locked_note_previews(cx: &mut TestAppContext) {
    let _g = guard("locked");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST locked", "the hidden text", cx);
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
    search(&ws, "hidden", cx);
    assert_eq!(shown(&ws, cx), Some(id));
    assert_eq!(preview_blocks(&ws, cx)[0].text.text, "the hidden text");
}

/// 7. A press in the preview opens the note as Return does, the caret
/// where it was pressed; nothing is selected in the preview.
#[gpui::test]
fn a_press_in_the_preview_opens_the_note(cx: &mut TestAppContext) {
    let _g = guard("press");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST pressed", "first line\n\nsecond line here\n\nthird line", cx);
    search(&ws, "second", cx);
    let row = cx.debug_bounds("preview-row-2").expect("the second block");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.search.open), "the search closed");
    assert_eq!(ws.read_with(cx, |ws, _| ws.current), Some(id));
    let caret = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.sel.map(|s| s.caret.block));
    let second = ws.read_with(cx, |ws, cx| ws.editor.read(cx).core.doc.blocks[1].id);
    assert_eq!(caret, Some(second), "the caret in the block pressed");
    assert_eq!(ws.read_with(cx, |ws, _| ws.search.recent.ids().first().copied()), Some(id), "recent, as Return");
    let _ = MouseButton::Left;
}

/// A reply's read-only editor still draws every block (no list).
#[gpui::test]
fn a_reply_editor_still_draws_all_its_blocks(cx: &mut TestAppContext) {
    use gpui::{AppContext, IntoElement, point};
    let _g = guard("reply");
    let blocks = from_markdown(&(0..200).map(|i| format!("Line {i}.")).collect::<Vec<_>>().join("\n\n"));
    let last = blocks.last().unwrap().id;
    let cx = cx.add_empty_window();
    let editor = cx.update(|_, cx| cx.new(|cx| crate::editor::Editor::read_only(blocks, cx)));
    let e = editor.clone();
    cx.draw(point(px(0.), px(0.)), size(px(600.), px(400.)), move |_, _| e.clone().into_any_element());
    assert!(editor.read_with(cx, |ed, _| ed.laid_out(last)), "the 200th block is laid out too");
}

/// Step 2's measure: 30 moves, each a note of 300 blocks shown in the
/// preview; the time of each move's frame (set, marked, drawn).
/// `cargo test --profile quick preview_move_timing -- --ignored --nocapture`
#[gpui::test]
#[ignore]
fn preview_move_timing(cx: &mut TestAppContext) {
    let _g = guard("timing");
    let (ws, cx) = open(cx);
    let body: Vec<String> = (0..300).map(|i| if i % 7 == 0 { format!("## Heading {i}") } else { format!("Line {i} of the bench note, with **bold** and a [link](https://example.invalid) and some words.") }).collect();
    let body = body.join("\n\n") + "\n\nthe benchword at the end.";
    for i in 0..31 {
        note(&ws, &format!("SYNC TEST bench {i:02}"), &body, cx);
    }
    search(&ws, "benchword", cx);
    let mut times = Vec::new();
    for _ in 0..30 {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        let t = std::time::Instant::now();
        cx.executor().advance_clock(PREVIEW_WAIT + Duration::from_millis(5));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        times.push(t.elapsed());
    }
    times.sort();
    println!("preview moves: median {:?}, max {:?}, over 16 ms: {}", times[15], times[29], times.iter().filter(|t| t.as_millis() > 16).count());
}

/// Opening the search shows the selected note at once; a move shows the
/// next one only after the wait, and the title stays the shown note's.
#[gpui::test]
fn opening_shows_at_once_and_the_title_follows_the_shown_note(cx: &mut TestAppContext) {
    let _g = guard("at-once");
    let (ws, cx) = open(cx);
    let a = note(&ws, "SYNC TEST alpha", "words", cx);
    let b = note(&ws, "SYNC TEST beta", "words", cx);
    ws.update_in(cx, |ws, window, cx| ws.open(a, window, cx));
    ws.update_in(cx, |ws, window, cx| ws.open(b, window, cx));
    cx.run_until_parked();
    ws.update_in(cx, |ws, window, cx| crate::search_overlay::open_search(ws, window, cx));
    cx.run_until_parked();
    let first = ws.read_with(cx, |ws, _| ws.search.results[0].id);
    assert_eq!(shown(&ws, cx), Some(first), "shown without a wait");
    let title = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, cx| super::preview_title(&ws.search, &ws.shared.read(cx).library));
    let result = |i: usize, ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.search.results[i].clone());
    // One move after a rest: shown at once, its title with it.
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let second = result(1, &ws, cx);
    assert_eq!((shown(&ws, cx), title(&ws, cx)), (Some(second.id), Some(second.title.clone())));
    // Moving on fast: it waits, and the title stays the shown note's.
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(title(&ws, cx), Some(second.title), "while the move waits, the title is the shown note's");
    rest(cx);
    let first = result(0, &ws, cx);
    assert_eq!(shown(&ws, cx), Some(first.id));
    assert_eq!(title(&ws, cx), Some(first.title));
}

/// Typing on while the same note stays selected: its marks change, its
/// blocks aren't set again.
#[gpui::test]
fn the_same_note_is_only_marked_again(cx: &mut TestAppContext) {
    let _g = guard("same");
    let (ws, cx) = open(cx);
    let id = note(&ws, "SYNC TEST same", "apple banana", cx);
    search(&ws, "apple", cx);
    assert_eq!(shown(&ws, cx), Some(id));
    let set = PREVIEW_SET.get();
    cx.simulate_keystrokes("space b a n");
    rest(cx);
    assert_eq!(shown(&ws, cx), Some(id));
    assert_eq!(PREVIEW_SET.get(), set, "not set again");
    let block = preview_blocks(&ws, cx)[0].id;
    let marks = ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).marks().clone());
    assert_eq!(marks.get(&block), Some(&vec![0..5, 6..9]));
}

/// A right-click in the preview opens no menu (the read-only editor's is
/// an AI reply's, "Insert into Note"), and the keys stay in the search:
/// a letter goes to the query and Escape closes it. Sent through the
/// window.
#[gpui::test]
fn a_right_click_in_the_preview_opens_no_menu(cx: &mut TestAppContext) {
    let _g = guard("right");
    let (ws, cx) = open(cx);
    note(&ws, "SYNC TEST right", "first line\n\nsecond line here\n\nthird line", cx);
    search(&ws, "second", cx);
    let at = cx.debug_bounds("preview-row-2").expect("the second block").center();
    cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, cx| ws.search.preview.read(cx).menu_open()), "a menu opened in the preview");
    assert!(ws.read_with(cx, |ws, _| ws.search.open), "the search stays open");
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.search.words().iter().any(|w| w.contains('x'))), "a letter still goes to the query: {:?}", ws.read_with(cx, |ws, _| ws.search.words().to_vec()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!ws.read_with(cx, |ws, _| ws.search.open), "Escape closes the search after a right-click in it");
}
