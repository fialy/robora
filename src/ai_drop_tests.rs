//! A note dragged onto the AI panel, from the sidebar or a tab, makes the
//! same chip as Ask About This Note; a locked note is refused; the panel
//! shows where a drop would land, for files from the Finder too.

use crate::app::Workspace;
use gpui::{Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, point, px};
use learning_skills_core::DocId;

fn open<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workspace>, DocId, &'a mut VisualTestContext, impl Sized + use<>) {
    let dir = crate::persistence::held_test_dir(&format!("ai-drop-{name}"));
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(Workspace::new_in);
    cx.run_until_parked();
    let id = ws.update(cx, |ws, cx| {
        ws.shared.update(cx, |s, _| {
            let id = s.library.create_note("SYNC TEST dragged", None).unwrap();
            crate::persistence::save_changes(&mut s.library);
            id
        })
    });
    ws.update_in(cx, |ws, window, cx| {
        ws.open(id, window, cx);
        ws.agent_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    (ws, id, cx, dir)
}

fn bounds(cx: &mut VisualTestContext, s: &str) -> Bounds<Pixels> {
    cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).unwrap_or_else(|| panic!("{s} isn't drawn"))
}

fn drawn(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(Box::leak(s.to_string().into_boxed_str())).is_some()
}

/// Press at `from`, move past the threshold, then to `to` (held).
fn lift(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    let (modifiers, held) = (Modifiers::none(), Some(MouseButton::Left));
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: from + point(px(12.), px(4.)), modifiers, pressed_button: held });
    cx.run_until_parked();
    cx.simulate_event(MouseMoveEvent { position: to, modifiers, pressed_button: held });
    cx.run_until_parked();
}

fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::none(), click_count: 1 });
    cx.run_until_parked();
}

fn chips(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, _| ws.asking_about.iter().map(|a| a.uid.clone()).collect())
}

fn uid(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> String {
    ws.read_with(cx, |ws, cx| ws.lib(cx).slug(id).unwrap().to_string())
}

fn parent(ws: &Entity<Workspace>, id: DocId, cx: &mut VisualTestContext) -> Option<DocId> {
    ws.read_with(cx, |ws, cx| ws.lib(cx).parent(id))
}

/// A sidebar row let go on the panel: its chip, as Ask About This Note
/// makes; the wash while it's over the panel; the note stays where it is
/// in the tree. A locked note: no chip, and nothing moves.
#[gpui::test]
fn a_note_row_dropped_on_the_panel_is_asked_about(cx: &mut TestAppContext) {
    let (ws, id, cx, _dir) = open(cx, "row");
    let at = bounds(cx, "agent-panel").center();
    let was = parent(&ws, id, cx);
    let row = bounds(cx, &format!("doc-row-{}", id.0)).center();
    lift(cx, row, at);
    assert!(drawn(cx, "agent-drop-mark"), "it shows where it would land");
    release(cx, at);
    assert!(!drawn(cx, "agent-drop-mark"));
    assert_eq!(chips(&ws, cx), [uid(&ws, id, cx)]);
    assert_eq!(parent(&ws, id, cx), was, "not a tree move");
    // Locked: refused, as Ask About This Note is.
    ws.update(cx, |ws, _| ws.asking_about.clear());
    crate::persistence::with_conn(|c| _ = crate::ai_lock_ui::set_in(c, &[id], true).unwrap());
    let row = bounds(cx, &format!("doc-row-{}", id.0)).center();
    lift(cx, row, at);
    release(cx, at);
    assert!(chips(&ws, cx).is_empty(), "a locked note is refused");
    assert_eq!(parent(&ws, id, cx), was);
}

/// A tab let go on the panel: its chip; the tab stays where it was.
#[gpui::test]
fn a_tab_dropped_on_the_panel_is_asked_about(cx: &mut TestAppContext) {
    let (ws, id, cx, _dir) = open(cx, "tab");
    let tabs = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.tab_strip_of(ws.panes.focused).0);
    let before = tabs(&ws, cx);
    let at = bounds(cx, "agent-panel").center();
    let tab = bounds(cx, "tab-0").center();
    lift(cx, tab, at);
    assert!(drawn(cx, "agent-drop-mark"), "it shows where it would land");
    release(cx, at);
    assert_eq!(chips(&ws, cx), [uid(&ws, id, cx)]);
    assert_eq!(tabs(&ws, cx), before, "the tab stays");
    assert!(!drawn(cx, "agent-drop-mark"));
}

/// Files from the Finder over the panel: the wash, until they leave.
#[gpui::test]
fn files_dragged_over_the_panel_show_where_they_land(cx: &mut TestAppContext) {
    let (_ws, _id, cx, _dir) = open(cx, "files");
    let at = bounds(cx, "agent-panel").center();
    let paths = gpui::ExternalPaths(vec![std::env::temp_dir().join("SYNC TEST none.md")].into());
    cx.simulate_event(gpui::FileDropEvent::Entered { position: at, paths });
    cx.simulate_event(gpui::FileDropEvent::Pending { position: at });
    cx.run_until_parked();
    assert!(drawn(cx, "agent-drop-mark"));
    cx.simulate_event(gpui::FileDropEvent::Exited);
    cx.run_until_parked();
    assert!(!drawn(cx, "agent-drop-mark"), "gone once they leave");
}
