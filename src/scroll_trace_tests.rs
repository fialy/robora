//! The scroll trace: numbers only, its own file (mode 600), only when on,
//! and it stops by itself.

use super::{FILE, Frame, HEADER, TEST_ON, Wheel, write_to};
use crate::app::Workspace;
use gpui::{Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, point, px};
use learning_skills_core::{Block, BlockId, BlockKind, RichText};

fn cells_are_numbers(text: &str) {
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(HEADER));
    let columns = HEADER.split(',').count();
    for line in lines {
        assert_eq!(line.split(',').count(), columns, "a row has the header's columns: {line}");
        let mut cells = line.split(',');
        let kind = cells.next().unwrap();
        assert!(kind == "frame" || kind == "wheel", "a row's kind: {line}");
        for c in cells {
            assert!(c.is_empty() || c == "NaN" || c.parse::<f64>().is_ok(), "only numbers in a row: {line}");
        }
    }
}

#[test]
fn rows_are_numbers_in_a_file_only_its_owner_reads() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::persistence::TestDir::new("trace-rows");
    let path = dir.0.join(FILE);
    write_to(&path, |ms| Frame { top: 12.5, extent: 900., mode: 2, target: 40., put: 38., jumps: 1, laid_out: 7, ..Default::default() }.line(ms));
    write_to(&path, |ms| Wheel { dy: -16., phase: 0, momentum: 4, taken: true, view: 1 }.line(ms));
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 3, "the header and two rows");
    cells_are_numbers(&text);
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

/// A link planted at the file's name: it isn't followed, and what it
/// points to stays as it was.
#[test]
fn a_link_at_its_name_is_not_followed() {
    let dir = crate::persistence::TestDir::new("trace-link");
    let target = dir.0.join("elsewhere.txt");
    std::fs::write(&target, "kept as it was").unwrap();
    let path = dir.0.join(FILE);
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(super::open(&path).is_err(), "opening through the link fails");
    write_to(&path, |ms| Frame::default().line(ms));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept as it was", "its target untouched");
    assert!(std::fs::symlink_metadata(&path).unwrap().file_type().is_symlink(), "the link left as it was");
}

#[test]
fn it_stops_by_itself_at_two_megabytes() {
    let dir = crate::persistence::TestDir::new("trace-cap");
    let path = dir.0.join(FILE);
    for _ in 0..40_000 {
        write_to(&path, |ms| Frame { top: 123456.7, extent: 765432.1, ..Default::default() }.line(ms));
    }
    let size = std::fs::metadata(&path).unwrap().len();
    assert!(size <= 2 * 1024 * 1024 + HEADER.len() as u64 + 1, "at most 2 MB: {size}");
    assert!(size > 2 * 1024 * 1024 - 200, "it ran up to the cap: {size}");
}

fn note_open<'a>(cx: &'a mut TestAppContext, name: &str) -> (crate::persistence::TestDir, gpui::Entity<Workspace>, &'a mut gpui::VisualTestContext) {
    let dir = crate::persistence::TestDir::new(name);
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.update(|window, _| window.activate_window());
    ws.update_in(cx, |ws, window, cx| {
        let n = ws.shared.update(cx, |sh, _| {
            let lib = &mut sh.library;
            let n = lib.create_note("SYNC TEST zebrafinch title", None).unwrap();
            lib.get_mut(n).unwrap().blocks = (0..200u64)
                .map(|i| {
                    let mut b = Block::new(BlockId(1 + i), BlockKind::Text);
                    b.text = RichText::plain(format!("Made-up kettlewhistle words, line {i}."));
                    b
                })
                .collect();
            crate::persistence::save_changes(lib);
            n
        });
        ws.open(n, window, cx);
    });
    cx.run_until_parked();
    (dir, ws, cx)
}

fn scroll(ws: &gpui::Entity<Workspace>, cx: &mut gpui::VisualTestContext) {
    let at = ws.read_with(cx, |ws, cx| ws.editor.read(cx).list.viewport_bounds().center());
    for _ in 0..20 {
        cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(-30.))), modifiers: Modifiers::none(), touch_phase: TouchPhase::Moved, ..Default::default() });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

/// A trace over a note whose title and text are known holds none of them,
/// nor its slug: frames and wheel events, numbers only.
#[gpui::test]
fn a_trace_over_a_note_holds_none_of_its_text(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    TEST_ON.set(true);
    let (dir, ws, cx) = note_open(cx, "trace-text");
    scroll(&ws, cx);
    TEST_ON.set(false);
    let text = std::fs::read_to_string(dir.0.join(FILE)).expect("the trace's file");
    assert!(text.lines().filter(|l| l.starts_with("frame,")).count() >= 10, "frames");
    assert!(text.lines().filter(|l| l.starts_with("wheel,")).count() >= 10, "wheel events");
    cells_are_numbers(&text);
    let slug = ws.read_with(cx, |ws, cx| ws.current.and_then(|c| ws.lib(cx).slug(c).map(str::to_string))).unwrap();
    for word in ["zebrafinch", "kettlewhistle", "SYNC TEST", "Made-up", slug.as_str()] {
        assert!(!text.contains(word), "the trace holds {word:?}");
    }
}

/// Not on: no file is made, whatever is scrolled.
#[gpui::test]
fn off_it_makes_no_file(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    TEST_ON.set(false);
    let (dir, ws, cx) = note_open(cx, "trace-off");
    scroll(&ws, cx);
    assert!(!dir.0.join(FILE).exists(), "no trace file");
}

/// The format bar's place in each frame: 1 and where it is while it
/// shows, 0 0 0 once it's gone; and the mouse selection's flag.
#[gpui::test]
fn a_frame_row_has_the_format_bar_where_it_is(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    TEST_ON.set(true);
    let (dir, ws, cx) = note_open(cx, "trace-bar");
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    let row = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let text = std::fs::read_to_string(dir.0.join(FILE)).unwrap();
        let last = text.lines().filter(|l| l.starts_with("frame,")).last().unwrap().to_string();
        let c: Vec<String> = last.split(',').map(str::to_string).collect();
        (c[13].clone(), c[14].parse::<f32>().unwrap(), c[15].parse::<f32>().unwrap(), c[16].clone())
    };
    ed.update(cx, |ed, cx| {
        ed.core.set_sel(learning_skills_core::Sel { anchor: learning_skills_core::Pos { block: BlockId(1), offset: 0 }, caret: learning_skills_core::Pos { block: BlockId(1), offset: 9 } });
        cx.notify();
    });
    let (bar, x, y, selecting) = row(cx);
    let at = cx.debug_bounds("format-bar").expect("the bar shows").origin;
    assert_eq!(bar, "1");
    assert!((x - f32::from(at.x)).abs() < 0.1 && (y - f32::from(at.y)).abs() < 0.1, "where it's drawn: {x},{y} for {at:?}");
    assert_eq!(selecting, "0");
    // A press in the note: a mouse selection begins, and the bar goes.
    let p = ed.read_with(cx, |ed, _| ed.text_cache.borrow().get(&BlockId(3)).expect("laid out").bounds.center());
    cx.simulate_event(gpui::MouseDownEvent { button: gpui::MouseButton::Left, position: p, modifiers: Modifiers::none(), click_count: 1, first_mouse: false });
    let (bar, x, y, selecting) = row(cx);
    assert_eq!((bar.as_str(), x, y, selecting.as_str()), ("0", 0., 0., "1"));
    cx.simulate_event(gpui::MouseUpEvent { button: gpui::MouseButton::Left, position: p, modifiers: Modifiers::none(), click_count: 1 });
    let (_, _, _, selecting) = row(cx);
    assert_eq!(selecting, "0");
    TEST_ON.set(false);
}

/// With a link's preview showing, a frame row is the preview's: its
/// `view` is 1 and its top is the preview's; with none, 0 and the note's.
/// The pictures decoded so far are in every frame row.
#[gpui::test]
fn with_a_preview_showing_the_frames_are_the_preview_s(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    TEST_ON.set(true);
    let (dir, ws, cx) = note_open(cx, "trace-preview");
    let last = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let text = std::fs::read_to_string(dir.0.join(FILE)).unwrap();
        let cols: Vec<&str> = HEADER.split(',').collect();
        let line = text.lines().filter(|l| l.starts_with("frame,")).last().unwrap().to_string();
        let c: Vec<String> = line.split(',').map(str::to_string).collect();
        let at = |name: &str| c[cols.iter().position(|h| *h == name).unwrap_or_else(|| panic!("no column {name}"))].clone();
        (at("view"), at("top").parse::<f32>().unwrap(), at("decoded"))
    };
    let (view, _, decoded) = last(cx);
    assert_eq!(view, "0", "the note's");
    assert!(decoded.parse::<u32>().is_ok(), "decoded is a count: {decoded:?}");
    // A preview of the same note, scrolled down by 300: its rows.
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    let slug = ws.read_with(cx, |ws, cx| ws.current.and_then(|c| ws.lib(cx).slug(c).map(str::to_string))).unwrap();
    cx.update(|window, cx| crate::editor::link_preview::open_for_test(&slug, ed.clone(), window, cx));
    cx.run_until_parked();
    let pv = cx.update(|window, cx| crate::editor::link_preview::shown_view(window, cx)).expect("a preview shows");
    pv.update(cx, |p, _| p.list.scroll_by(px(300.)));
    let (view, top, _) = last(cx);
    assert_eq!(view, "1", "the preview's");
    let want = pv.read_with(cx, |p, _| -f32::from(p.list.scroll_px_offset_for_scrollbar().y));
    assert!(want > 100. && (top - want).abs() < 0.1, "the preview's top {want}, not the note's: {top}");
    TEST_ON.set(false);
    cells_are_numbers(&std::fs::read_to_string(dir.0.join(FILE)).unwrap());
}

/// With a preview open over the note, one trackpad event is logged by
/// both views: each row says whose it is, the preview's took it, and the
/// note's (standing down under the preview) didn't.
#[gpui::test]
fn a_wheel_row_says_whose_it_is(cx: &mut TestAppContext) {
    let _look = crate::design::theme_tests::hold_look();
    TEST_ON.set(true);
    crate::design::pace::set_on(true);
    let (dir, ws, cx) = note_open(cx, "trace-wheel-view");
    let ed = ws.read_with(cx, |ws, _| ws.editor.clone());
    let slug = ws.read_with(cx, |ws, cx| ws.current.and_then(|c| ws.lib(cx).slug(c).map(str::to_string))).unwrap();
    cx.update(|window, cx| crate::editor::link_preview::open_for_test(&slug, ed.clone(), window, cx));
    cx.run_until_parked();
    let pv = cx.update(|window, cx| crate::editor::link_preview::shown_view(window, cx)).expect("a preview shows");
    let at = pv.read_with(cx, |p, _| p.list.viewport_bounds().center());
    let note_bounds = ed.read_with(cx, |e, _| e.list.viewport_bounds());
    assert!(note_bounds.contains(&at), "the point is over both views");
    let before = std::fs::read_to_string(dir.0.join(FILE)).unwrap().lines().filter(|l| l.starts_with("wheel,")).count();
    crate::design::pace::TEST_PHASES.set(Some((4, 0)));
    cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(-30.))), modifiers: Modifiers::none(), touch_phase: TouchPhase::Moved, ..Default::default() });
    crate::design::pace::TEST_PHASES.set(None);
    cx.run_until_parked();
    TEST_ON.set(false);
    let text = std::fs::read_to_string(dir.0.join(FILE)).unwrap();
    cells_are_numbers(&text);
    let cols: Vec<&str> = HEADER.split(',').collect();
    let col = |name: &str| cols.iter().position(|h| *h == name).unwrap();
    let rows: Vec<(String, String)> = text
        .lines()
        .filter(|l| l.starts_with("wheel,"))
        .skip(before)
        .map(|l| {
            let c: Vec<&str> = l.split(',').collect();
            (c[col("view")].to_string(), c[col("taken")].to_string())
        })
        .collect();
    assert!(rows.contains(&("1".into(), "1".into())), "the preview's row, taken: {rows:?}");
    assert!(rows.iter().all(|r| r.0 == "0" || r.0 == "1"), "every row says whose: {rows:?}");
    assert!(rows.iter().filter(|r| r.0 == "0").all(|r| r.1 == "0"), "the note's, not taken: {rows:?}");
}
